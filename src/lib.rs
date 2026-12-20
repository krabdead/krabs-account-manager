mod grid;
mod roblox;
mod settings;
mod store;
mod status;
mod servers;
#[allow(dead_code)] // format() is for display only
mod hotkeys;
mod rejoin;
mod thumbs;
mod background;
mod history;
mod drops;
mod capture;
mod dropcfg;
mod dropstats;
mod shots;
mod discord;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use store::{Account, StoreError};
use tauri::{Emitter, Manager, State, Url, WebviewUrl, WebviewWindowBuilder};

const MIN_PASSWORD: usize = 8;

#[derive(Default)]
struct Session {
    password: Option<String>,
    accounts: Vec<Account>,
    can_save: bool,
    busy: bool,
}

#[derive(Clone)]
struct Client {
    pid: u32,
    hwnd: isize, // HWND is not Send; cast at use
    user_id: Option<u64>,
    name: String,
    display_name: String,
}

/// CSS px relative to the main webview's top-left. visible: real window docked there;
/// not visible: window parked behind the app.
#[derive(Deserialize, Clone)]
struct Tile {
    pid: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible: bool,
}

#[derive(Serialize)]
struct ClientInfo {
    pid: u32,
    user_id: Option<u64>,
    name: String,
    display_name: String,
    status: String,
    /// "" | "watching" (auto-rejoin on) | "gave_up"
    rejoin: String,
    /// seconds since this app launched it (None for windows it didn't launch)
    secs: Option<u64>,
}

struct AppState {
    clients: Mutex<Vec<Client>>,
    layout: Mutex<Vec<Tile>>,
    session: Mutex<Session>,
    client: reqwest::Client,
    multi_warning: Option<String>,
    rejoin: Mutex<rejoin::Rejoiner>,
    /// where each auto-rejoin account goes back to
    targets: Mutex<HashMap<u64, roblox::LaunchTarget>>,
    hotkeys: Mutex<Option<hotkeys::Hotkeys>>,
    history: Mutex<history::History>,
    sessions: Mutex<history::Sessions>,
    /// set in setup; lets helpers that only get &AppState emit events
    app: std::sync::OnceLock<tauri::AppHandle>,
    /// quiet_background on? (mirrors settings so the 1 s loop needn't read the file)
    quiet: std::sync::atomic::AtomicBool,
    /// pid currently treated as "in front" by quiet mode (None = nothing applied, Some(0) = none in front, all quiet)
    quiet_front: Mutex<Option<u32>>,
    /// set by the tray's Quit so CloseRequested really closes even with close_to_tray
    quitting: std::sync::atomic::AtomicBool,
}

#[derive(Serialize, Clone)]
struct PublicAccount {
    user_id: u64,
    name: String,
    display_name: String,
    group: String,
    note: String,
    color: String,
}

impl From<&Account> for PublicAccount {
    fn from(a: &Account) -> Self {
        Self {
            user_id: a.user_id,
            name: a.name.clone(),
            display_name: a.display_name.clone(),
            group: a.group.clone(),
            note: a.note.clone(),
            color: a.color.clone(),
        }
    }
}

#[derive(Serialize)]
struct StartupInfo {
    needs_setup: bool,
    multi_instance_warning: Option<String>,
}

#[derive(Serialize)]
struct UnlockResult {
    accounts: Vec<PublicAccount>,
    warning: Option<String>,
}

fn publics(accts: &[Account]) -> Vec<PublicAccount> {
    accts.iter().map(PublicAccount::from).collect()
}

/// Locked session or poisoned mutex both map to an error string.
fn unlocked(s: &Session) -> Result<(), String> {
    if s.password.is_none() {
        return Err("Locked".into());
    }
    Ok(())
}

/// Marks the session busy; clears it on drop so every exit path resets it.
struct BusyGuard<'a>(&'a Mutex<Session>);
impl<'a> BusyGuard<'a> {
    fn new(m: &'a Mutex<Session>) -> Result<Self, String> {
        let mut s = m.lock().map_err(|e| e.to_string())?;
        unlocked(&s)?;
        if s.busy {
            return Err("Busy, wait for the current task".into());
        }
        s.busy = true;
        Ok(Self(m))
    }
}
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            s.busy = false;
        }
    }
}

#[tauri::command]
fn startup_info(state: State<'_, AppState>) -> StartupInfo {
    StartupInfo {
        needs_setup: store::needs_setup(&store::accounts_file()),
        multi_instance_warning: state.multi_warning.clone(),
    }
}

// async = off the main thread, so scrypt doesn't freeze the window
#[tauri::command]
async fn create_password(password: String, state: State<'_, AppState>) -> Result<Vec<PublicAccount>, String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("Password must be at least {MIN_PASSWORD} characters"));
    }
    let path = store::accounts_file();
    // [] if no file, the list if v1; a v2 file with another password is refused, never wiped
    let accounts = match store::load_accounts(&password, &path) {
        Ok(a) => a,
        Err(StoreError::WrongPassword) => return Err("An account file already exists".into()),
        Err(e) => return Err(e.to_string()),
    };
    store::save_accounts(&accounts, &password, &path).map_err(|e| e.to_string())?;
    let out = publics(&accounts);
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    *s = Session { password: Some(password), accounts, can_save: true, busy: false };
    Ok(out)
}

#[tauri::command]
async fn unlock(password: String, state: State<'_, AppState>) -> Result<UnlockResult, String> {
    let path = store::accounts_file();
    let (accounts, can_save, warning) = match store::load_accounts(&password, &path) {
        Ok(a) => (a, true, None),
        Err(StoreError::WrongPassword) => return Err("Wrong password".into()),
        Err(e) => (Vec::new(), false, Some(format!("Could not load accounts, saving is disabled: {e}"))),
    };
    let out = publics(&accounts);
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    s.password = Some(password);
    s.accounts = accounts;
    s.can_save = can_save;
    Ok(UnlockResult { accounts: out, warning })
}

#[tauri::command]
fn lock(state: State<'_, AppState>) {
    undock_all_inner(&state);
    if let Ok(mut s) = state.session.lock() {
        s.password = None;
        s.accounts.clear();
    }
}

/// Opens an incognito login window and polls its cookie jar; None if the user closes it.
async fn wait_for_cookie(app: &tauri::AppHandle) -> Result<Option<String>, String> {
    if let Some(w) = app.get_webview_window("login") {
        let _ = w.set_focus();
        return Err("Login already open".into());
    }
    let login_url: Url = "https://www.roblox.com/login".parse().map_err(|e| format!("{e}"))?;
    let cookie_url: Url = "https://www.roblox.com/".parse().map_err(|e| format!("{e}"))?;
    WebviewWindowBuilder::new(app, "login", WebviewUrl::External(login_url))
        .title("Roblox login")
        .inner_size(480.0, 720.0)
        .incognito(true)
        .build()
        .map_err(|e| format!("Login window failed: {e}"))?;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(w) = app.get_webview_window("login") else { return Ok(None) };
        // errors are normal while the page is still loading
        if let Ok(cookies) = w.cookies_for_url(cookie_url.clone()) {
            if let Some(c) = cookies.iter().find(|c| c.name() == ".ROBLOSECURITY" && !c.value().is_empty()) {
                let v = c.value().to_string();
                let _ = w.close();
                return Ok(Some(v));
            }
        }
    }
}

#[tauri::command]
async fn add_account(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Option<PublicAccount>, String> {
    // busy only after login: the login window can stay open for minutes (second window is refused anyway)
    let Some(cookie) = wait_for_cookie(&app).await? else { return Ok(None) };
    let _busy = BusyGuard::new(&state.session)?;
    let user = roblox::get_user(&state.client, &cookie).await.map_err(|e| e.to_string())?;
    let acct = Account { user_id: user.user_id, name: user.name, display_name: user.display_name, cookie, ..Default::default() };
    let public = PublicAccount::from(&acct);
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    unlocked(&s)?; // locked while the login window was open
    // re-added account moves to the end, matching the UI
    s.accounts.retain(|a| a.user_id != acct.user_id);
    s.accounts.push(acct);
    if s.can_save {
        let pw = s.password.clone().unwrap_or_default();
        store::save_accounts(&s.accounts, &pw, &store::accounts_file()).map_err(|e| e.to_string())?;
    }
    Ok(Some(public))
}

#[tauri::command]
async fn remove_account(user_id: u64, state: State<'_, AppState>) -> Result<Vec<PublicAccount>, String> {
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    unlocked(&s)?;
    s.accounts.retain(|a| a.user_id != user_id);
    if s.can_save {
        let pw = s.password.clone().unwrap_or_default();
        store::save_accounts(&s.accounts, &pw, &store::accounts_file()).map_err(|e| e.to_string())?;
    }
    if let Ok(mut r) = state.rejoin.lock() {
        r.untrack(user_id);
    }
    Ok(publics(&s.accounts))
}

/// Sets an account's group, note and colour (shown on its card).
#[tauri::command]
async fn update_account(
    user_id: u64,
    group: String,
    note: String,
    color: String,
    state: State<'_, AppState>,
) -> Result<Vec<PublicAccount>, String> {
    let color = color.trim().to_string();
    if !color.is_empty() && !(color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())) {
        return Err("Colour must look like #a855f7".into());
    }
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    unlocked(&s)?;
    let a = s.accounts.iter_mut().find(|a| a.user_id == user_id).ok_or("Account not found")?;
    a.group = group.trim().chars().take(40).collect();
    a.note = note.trim().chars().take(300).collect();
    a.color = color;
    if s.can_save {
        let pw = s.password.clone().unwrap_or_default();
        store::save_accounts(&s.accounts, &pw, &store::accounts_file()).map_err(|e| e.to_string())?;
    }
    Ok(publics(&s.accounts))
}

/// Online / in-game, Robux and login health for each account (one Roblox round-trip set per account).
#[tauri::command]
async fn account_status(user_ids: Vec<u64>, state: State<'_, AppState>) -> Result<Vec<status::AccountStatus>, String> {
    let picked: Vec<(u64, String)> = {
        let s = state.session.lock().map_err(|e| e.to_string())?;
        unlocked(&s)?;
        user_ids.iter().filter_map(|id| s.accounts.iter().find(|a| a.user_id == *id)).map(|a| (a.user_id, a.cookie.clone())).collect()
    };
    // all accounts at once: sequential was ~2 round-trips × N
    let tasks: Vec<_> = picked
        .into_iter()
        .map(|(id, cookie)| {
            let c = state.client.clone();
            tauri::async_runtime::spawn(async move { status::status(&c, &cookie, id).await })
        })
        .collect();
    let mut out = Vec::with_capacity(tasks.len());
    for t in tasks {
        if let Ok(s) = t.await {
            out.push(s);
        }
    }
    Ok(out)
}

/// Server browser: one page of a game's public servers (biggest first, or smallest first).
#[tauri::command]
async fn list_servers(
    place: String,
    cursor: Option<String>,
    small_first: Option<bool>,
    state: State<'_, AppState>,
) -> Result<servers::ServerPage, String> {
    let place_id = roblox::parse_place_id(&place)?.ok_or("Enter a game first")?;
    servers::list_servers(&state.client, place_id, cursor.as_deref(), small_first.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

/// Headshot image URLs (rbxcdn) for accounts: [(user_id, url)].
#[tauri::command]
async fn avatars(user_ids: Vec<u64>, state: State<'_, AppState>) -> Result<Vec<(u64, String)>, String> {
    thumbs::avatars(&state.client, &user_ids).await.map_err(|e| e.to_string())
}

/// Name + icon for saved games; entries that aren't a place id or game link are skipped.
#[tauri::command]
async fn game_info(places: Vec<String>, state: State<'_, AppState>) -> Result<Vec<thumbs::GameInfo>, String> {
    let ids: Vec<u64> = places.iter().filter_map(|p| roblox::parse_place_id(p).ok().flatten()).collect();
    thumbs::games(&state.client, &ids).await.map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize)]
struct ExportAccount {
    user_id: u64,
    name: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    color: String,
}

/// Backup file: account labels + settings. Never logins/cookies.
#[derive(Serialize, Deserialize)]
struct ExportFile {
    app: String,
    version: u32,
    accounts: Vec<ExportAccount>,
    settings: settings::Settings,
}

#[tauri::command]
fn export_data(state: State<'_, AppState>) -> Result<String, String> {
    let s = state.session.lock().map_err(|e| e.to_string())?;
    unlocked(&s)?;
    let file = ExportFile {
        app: "krabs-account-manager".into(),
        version: 1,
        accounts: s
            .accounts
            .iter()
            .map(|a| ExportAccount {
                user_id: a.user_id,
                name: a.name.clone(),
                group: a.group.clone(),
                note: a.note.clone(),
                color: a.color.clone(),
            })
            .collect(),
        settings: settings::load(&settings::settings_file()),
    };
    serde_json::to_string_pretty(&file).map_err(|e| e.to_string())
}

/// Applies a backup: labels go onto accounts already added here (matched by user id); saved games,
/// private servers and groups are merged in; other settings are taken from the file.
/// Returns (accounts, how many accounts matched, how many in the file).
#[tauri::command]
fn import_data(json: String, state: State<'_, AppState>) -> Result<(Vec<PublicAccount>, usize, usize), String> {
    if json.len() > 2_000_000 {
        return Err("File too big".into());
    }
    let file: ExportFile = serde_json::from_str(&json).map_err(|_| "Not a Krab's Account Manager backup")?;
    if file.app != "krabs-account-manager" {
        return Err("Not a Krab's Account Manager backup".into());
    }
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    unlocked(&s)?;
    let mut matched = 0;
    for e in &file.accounts {
        if let Some(a) = s.accounts.iter_mut().find(|a| a.user_id == e.user_id) {
            let ok_color = e.color.is_empty()
                || (e.color.len() == 7 && e.color.starts_with('#') && e.color[1..].chars().all(|c| c.is_ascii_hexdigit()));
            a.group = e.group.trim().chars().take(40).collect();
            a.note = e.note.trim().chars().take(300).collect();
            a.color = if ok_color { e.color.clone() } else { String::new() };
            matched += 1;
        }
    }
    if s.can_save {
        let pw = s.password.clone().unwrap_or_default();
        store::save_accounts(&s.accounts, &pw, &store::accounts_file()).map_err(|e| e.to_string())?;
    }
    let path = settings::settings_file();
    let cur = settings::load(&path);
    let mut new = file.settings;
    new.games.extend(cur.games);
    new.private_servers.extend(cur.private_servers);
    new.groups.extend(cur.groups);
    if new.hotkeys.is_empty() {
        new.hotkeys = cur.hotkeys; // an old/odd backup must not wipe the user's hotkeys
    }
    settings::clean(&mut new); // dedups (first wins = the file's), caps, validates
    settings::save(&new, &path)?;
    let out = (publics(&s.accounts), matched, file.accounts.len());
    drop(s);
    if !new.auto_rejoin {
        // same as save_settings: rejoin turned off stops watching
        if let Ok(mut r) = state.rejoin.lock() {
            *r = rejoin::Rejoiner::new();
        }
    }
    Ok(out)
}

/// Turns the launch box into a target: friend to follow, private server link, place (optionally one shared
/// public server for all `need` accounts), or the Roblox home screen.
async fn resolve_target(
    state: &AppState,
    cookie: &str,
    place: &str,
    same_server: bool,
    need: u32,
    follow: &str,
    job_id: &str,
) -> Result<roblox::LaunchTarget, String> {
    use roblox::LaunchTarget as T;
    let job_id = job_id.trim();
    if !job_id.is_empty() {
        // a server picked in the server browser
        if job_id.len() > 64 || !job_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return Err("Bad server id".into());
        }
        let place_id = roblox::parse_place_id(place)?.ok_or("Pick a game first")?;
        return Ok(T::Server { place_id, job_id: job_id.to_string() });
    }
    let follow = follow.trim();
    if !follow.is_empty() {
        let id = servers::user_id_by_name(&state.client, follow).await.map_err(|e| e.to_string())?;
        return id.map(|user_id| T::Follow { user_id }).ok_or_else(|| format!("No Roblox user named {follow}"));
    }
    if let Some(link) = servers::parse_private_link(place) {
        return Ok(match link {
            servers::PrivateLink::Direct { place_id, link_code } => T::Private { place_id, link_code },
            servers::PrivateLink::Share { code } => {
                let (place_id, link_code) = servers::resolve_share(&state.client, cookie, &code).await.map_err(|e| e.to_string())?;
                T::Private { place_id, link_code }
            }
        });
    }
    Ok(match roblox::parse_place_id(place)? {
        None => T::Home,
        Some(p) if same_server => match servers::pick_server(&state.client, p, need).await.map_err(|e| e.to_string())? {
            Some(job_id) => T::Server { place_id: p, job_id },
            None => T::Place(p), // no public server with room for everyone: let Roblox pick
        },
        Some(p) => T::Place(p),
    })
}

fn describe(t: &roblox::LaunchTarget) -> String {
    use roblox::LaunchTarget as T;
    match t {
        T::Home => "Roblox home".into(),
        T::Place(p) => format!("Place {p}"),
        T::Server { place_id, .. } => format!("Picked server in place {place_id}"),
        T::Follow { user_id } => format!("Joined user {user_id}"),
        T::Private { place_id, .. } => format!("Private server in place {place_id}"),
    }
}

fn fmt_dur(d: Duration) -> String {
    let m = d.as_secs() / 60;
    if m >= 60 { format!("{}h {:02}m", m / 60, m % 60) } else { format!("{m}m") }
}

/// Appends to the history log (saved to disk) and tells the UI to refresh. Never fails.
fn log_event(state: &AppState, user_id: Option<u64>, name: &str, kind: &str, detail: String) {
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut h) = state.history.lock() {
        h.push(history::Event { ts, user_id, name: name.to_string(), kind: kind.to_string(), detail: detail.clone() });
        let _ = h.save(&history::history_file());
    }
    if let Some(app) = state.app.get() {
        let _ = app.emit("history", ());
        if kind != "drop" {
            discord::notify(app, kind, name, &detail, None); // drops send their own, with the screenshot
        }
    }
}

#[tauri::command]
fn get_history(limit: Option<usize>, state: State<'_, AppState>) -> Vec<history::Event> {
    state.history.lock().map(|h| h.recent(limit.unwrap_or(200).min(500))).unwrap_or_default()
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    let mut h = state.history.lock().map_err(|e| e.to_string())?;
    h.clear();
    h.save(&history::history_file())
}

/// Launches one account and waits up to `wait_secs` for its window; returns its pid when found.
async fn launch_one(
    state: &AppState,
    a: &Account,
    target: &roblox::LaunchTarget,
    wait_secs: u32,
) -> Result<Option<u32>, roblox::RobloxError> {
    let snapshot: Vec<u32> = grid::roblox_windows().unwrap_or_default().iter().map(|w| w.0).collect();
    roblox::launch_target(&state.client, &a.cookie, target).await?;
    if let Ok(mut r) = state.rejoin.lock() {
        r.note_launch(Instant::now());
    }
    for _ in 0..wait_secs {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Some((pid, hwnd)) = find_new_window(&snapshot, state) {
            if let Ok(mut c) = state.clients.lock() {
                // drop an "adopted" entry for this pid and this account's dead (crashed) tiles
                c.retain(|c| c.pid != pid && !(c.user_id == Some(a.user_id) && !grid::pid_alive(c.pid)));
                c.push(Client { pid, hwnd, user_id: Some(a.user_id), name: a.name.clone(), display_name: a.display_name.clone() });
            }
            if let Ok(mut s) = state.sessions.lock() {
                s.start(pid, a.user_id);
            }
            log_event(state, Some(a.user_id), &a.name, "launch", describe(target));
            return Ok(Some(pid));
        }
    }
    Ok(None)
}

#[tauri::command]
async fn launch_accounts(
    user_ids: Vec<u64>,
    place: String,
    same_server: Option<bool>,
    follow: Option<String>,
    job_id: Option<String>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let _busy = BusyGuard::new(&state.session)?;
    let picked: Vec<Account> = {
        let s = state.session.lock().map_err(|e| e.to_string())?;
        user_ids
            .iter()
            .filter_map(|id| s.accounts.iter().find(|a| a.user_id == *id).cloned())
            .collect()
    };
    let Some(first) = picked.first() else { return Ok(Vec::new()) };
    let _ = app.emit("status", "Finding the server…");
    let follow = follow.unwrap_or_default();
    let job_id = job_id.unwrap_or_default();
    let target =
        resolve_target(&state, &first.cookie, &place, same_server.unwrap_or(false), picked.len() as u32, &follow, &job_id)
            .await?;
    let st0 = settings::load(&settings::settings_file());
    let mut errors = Vec::new();
    let mut last_start: Option<Instant> = None;
    for (i, a) in picked.iter().enumerate() {
        if let Some(t) = last_start {
            // quick back-to-back launches trigger Roblox's bot check more
            let gap = Duration::from_secs(st0.launch_delay_secs.clamp(10, 120) as u64);
            tokio::time::sleep(gap.saturating_sub(t.elapsed())).await;
        }
        let _ = app.emit("status", format!("Launching {}…", a.name));
        last_start = Some(Instant::now());
        // the last account gets a longer wait since nothing else follows it
        let secs = if i + 1 == picked.len() { 30 } else { 15 };
        match launch_one(&state, a, &target, secs).await {
            Ok(Some(pid)) => {
                // kept for every launch: the Games page reads the place from it
                if let Ok(mut t) = state.targets.lock() {
                    t.insert(a.user_id, target.clone());
                }
                let wanted = st0.rejoin_accounts.is_empty() || st0.rejoin_accounts.contains(&a.user_id);
                if st0.auto_rejoin && wanted {
                    if let Ok(mut r) = state.rejoin.lock() {
                        r.track(a.user_id, pid, String::new());
                    }
                }
            }
            // no window seen: drop an old watch so rejoin can't start a 2nd session of this account
            Ok(None) => {
                if let Ok(mut r) = state.rejoin.lock() {
                    r.untrack(a.user_id);
                }
            }
            Err(roblox::RobloxError::CookieInvalid) => {
                errors.push(format!("{}: Cookie expired or invalid. Remove and re-add this account.", a.name))
            }
            Err(e) => errors.push(format!("{}: {e}", a.name)),
        }
    }
    let mut st = settings::load(&settings::settings_file());
    if !place.trim().is_empty() {
        // an empty launch must not erase the remembered place
        st.last_place = place;
        let _ = settings::save(&st, &settings::settings_file());
    }
    let ok = picked.len() - errors.len();
    let docked = state.layout.lock().map(|l| !l.is_empty()).unwrap_or(false);
    if st.auto_arrange && ok > 0 && !docked {
        let _ = app.emit("status", "Arranging windows…");
        if let Err(e) = grid::arrange_roblox_windows() {
            errors.push(format!("Arrange: {e}"));
        }
    }
    Ok(errors)
}

/// A Roblox window whose pid is in neither the snapshot nor the tracked clients.
fn find_new_window(snapshot: &[u32], state: &AppState) -> Option<(u32, isize)> {
    // only windows already tied to an account count as known; adopted "Roblox" ones may be ours
    let known: Vec<u32> =
        state.clients.lock().ok()?.iter().filter(|c| c.user_id.is_some()).map(|c| c.pid).collect();
    grid::roblox_windows()
        .ok()?
        .into_iter()
        .find(|(p, _)| !snapshot.contains(p) && !known.contains(p))
        .map(|(p, h)| (p, h as isize))
}

fn undock_all_inner(state: &AppState) {
    if let Ok(c) = state.clients.lock() {
        let hs: Vec<HWND> = c.iter().map(|c| c.hwnd as HWND).collect();
        grid::undock(&hs);
    }
    if let Ok(mut l) = state.layout.lock() {
        l.clear();
    }
}

/// Positions tracked windows over their tiles; origin = webview client-area top-left.
fn apply(state: &AppState, window: &tauri::WebviewWindow) -> Result<(), String> {
    let tiles = state.layout.lock().map_err(|e| e.to_string())?.clone();
    // minimized: inner_position is ~-32000; placing there would strand Roblox off-screen
    // hidden in the tray: docking onto an invisible owner would strand Roblox
    if tiles.is_empty() || window.is_minimized().unwrap_or(false) || !window.is_visible().unwrap_or(true) {
        return Ok(());
    }
    let clients = state.clients.lock().map_err(|e| e.to_string())?.clone();
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as HWND;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let o = window.inner_position().map_err(|e| e.to_string())?;
    let (mut docked, mut parked) = (Vec::new(), Vec::new());
    for t in &tiles {
        let Some(c) = clients.iter().find(|c| c.pid == t.pid) else { continue };
        let hwnd = c.hwnd as HWND;
        if c.hwnd == 0 || grid::window_pid(hwnd) != Some(t.pid) {
            continue;
        }
        if t.visible {
            let r = (o.x + (t.x * scale).round() as i32, o.y + (t.y * scale).round() as i32,
                     (t.w * scale).round() as i32, (t.h * scale).round() as i32);
            docked.push(grid::Placement { hwnd, rect: r });
        } else {
            parked.push(hwnd);
        }
    }
    grid::dock(owner, &docked);
    grid::park(&parked);
    Ok(())
}

#[tauri::command]
async fn list_clients(state: State<'_, AppState>) -> Result<Vec<ClientInfo>, String> {
    // (user, gave_up) of auto-rejoin watches; read before taking the clients lock
    let watched: Vec<(u64, bool)> =
        state.rejoin.lock().map(|r| r.watches().iter().map(|w| (w.user_id, w.gave_up)).collect()).unwrap_or_default();
    let wins = grid::roblox_windows().unwrap_or_default();
    let mut cs = state.clients.lock().map_err(|e| e.to_string())?;
    // lock order: clients -> sessions (nothing takes them the other way round)
    let sess = state.sessions.lock().map_err(|e| e.to_string())?;
    for (pid, h) in &wins {
        if !cs.iter().any(|c| c.pid == *pid) {
            cs.push(Client {
                pid: *pid,
                hwnd: *h as isize,
                user_id: None,
                name: "Roblox".into(),
                display_name: "Roblox".into(),
            });
        }
    }
    Ok(cs
        .iter_mut()
        .map(|c| {
            if grid::window_pid(c.hwnd as HWND) != Some(c.pid) {
                c.hwnd = wins.iter().find(|w| w.0 == c.pid).map_or(0, |w| w.1 as isize);
            }
            let status = if !grid::pid_alive(c.pid) {
                "closed"
            } else if c.hwnd == 0 || grid::is_hung(c.hwnd as HWND) {
                "loading"
            } else {
                "running"
            };
            ClientInfo {
                pid: c.pid,
                user_id: c.user_id,
                name: c.name.clone(),
                display_name: c.display_name.clone(),
                status: status.into(),
                rejoin: match watched.iter().find(|w| Some(w.0) == c.user_id) {
                    Some((_, true)) => "gave_up",
                    Some(_) => "watching",
                    None => "",
                }
                .into(),
                secs: sess.elapsed_secs(c.pid),
            }
        })
        .collect())
}

#[tauri::command]
fn dock_layout(tiles: Vec<Tile>, window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    *state.layout.lock().map_err(|e| e.to_string())? = tiles;
    apply(&state, &window)
}

#[tauri::command]
/// Leaving the Dashboard: minimize the docked windows (they come back on return) instead of leaving them
/// floating over the other pages.
fn undock_all(state: State<'_, AppState>) {
    park_docked(&state);
}

fn park_docked(state: &AppState) {
    let docked: Vec<u32> = state.layout.lock().map(|l| l.iter().map(|t| t.pid).collect()).unwrap_or_default();
    if let Ok(c) = state.clients.lock() {
        let hs: Vec<HWND> = c
            .iter()
            .filter(|c| c.hwnd != 0 && docked.contains(&c.pid) && grid::window_pid(c.hwnd as HWND) == Some(c.pid))
            .map(|c| c.hwnd as HWND)
            .collect();
        grid::park(&hs);
    }
    if let Ok(mut l) = state.layout.lock() {
        l.clear();
    }
}

#[tauri::command]
fn focus_client(pid: u32, state: State<'_, AppState>) {
    let h = state.clients.lock().ok().and_then(|c| c.iter().find(|c| c.pid == pid).map(|c| c.hwnd));
    if let Some(h) = h.filter(|h| *h != 0) {
        grid::focus(h as HWND);
    }
}

#[tauri::command]
fn close_client(pid: u32, state: State<'_, AppState>) {
    // closed on purpose: never auto-rejoin it
    let who = state.clients.lock().ok().and_then(|c| c.iter().find(|c| c.pid == pid).map(|c| (c.user_id, c.name.clone())));
    let uid = who.as_ref().and_then(|w| w.0);
    if let (Some(uid), Ok(mut r)) = (uid, state.rejoin.lock()) {
        r.untrack(uid);
    }
    if grid::pid_alive(pid) {
        if grid::kill_roblox(pid) {
            let dur = state.sessions.lock().ok().and_then(|mut s| s.end(pid)).map(|(_, d)| fmt_dur(d));
            let name = who.map(|w| w.1).unwrap_or_else(|| "Roblox".into());
            log_event(state.inner(), uid, &name, "closed", dur.map(|d| format!("Closed after {d}")).unwrap_or_default());
        }
    } else if let Ok(mut c) = state.clients.lock() {
        c.retain(|c| c.pid != pid); // dismiss the closed entry
    }
}

#[tauri::command]
async fn arrange_windows() -> Result<usize, String> {
    grid::arrange_roblox_windows()
}

#[tauri::command]
async fn close_all_roblox(state: State<'_, AppState>) -> Result<usize, String> {
    Ok(kill_all_roblox(&state))
}

/// Ends every Roblox client: visible ones plus tracked ones (hidden, off-page windows aren't enumerated).
fn kill_all_roblox(state: &AppState) -> usize {
    if let Ok(mut r) = state.rejoin.lock() {
        *r = rejoin::Rejoiner::new(); // closed on purpose: stop auto-rejoin for all
    }
    let mut pids: Vec<u32> = grid::roblox_windows().unwrap_or_default().into_iter().map(|w| w.0).collect();
    if let Ok(c) = state.clients.lock() {
        pids.extend(c.iter().map(|c| c.pid));
    }
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter().filter(|&p| grid::kill_roblox(p)).count()
}

#[tauri::command]
fn get_settings() -> settings::Settings {
    settings::load(&settings::settings_file())
}

#[tauri::command]
fn save_settings(mut settings: settings::Settings, state: State<'_, AppState>) -> Result<settings::Settings, String> {
    settings::clean(&mut settings);
    settings::save(&settings, &settings::settings_file())?;
    if !settings.auto_rejoin {
        if let Ok(mut r) = state.rejoin.lock() {
            *r = rejoin::Rejoiner::new();
        }
    }
    state.quiet.store(settings.quiet_background, std::sync::atomic::Ordering::Relaxed);
    if let Err(e) = set_autostart(settings.start_with_windows) {
        return Err(format!("Settings saved, but start with Windows failed: {e}"));
    }
    Ok(settings)
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "KrabsAccountManager";

/// Adds/removes this exe in HKCU\...\Run (no admin needed). The `--autostart` flag lets the app
/// start hidden in the tray when start_minimized is on.
fn set_autostart(on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (key, name) = (w(RUN_KEY), w(RUN_VALUE));
    // SAFETY: all strings are NUL-terminated UTF-16 that outlive the calls
    unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let data = w(&format!("\"{}\" --autostart", exe.display()));
            let rc = RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32);
            if rc != 0 {
                return Err(format!("registry error {rc}"));
            }
        } else {
            let rc = RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
            if rc != 0 && rc != 2 {
                // 2 = ERROR_FILE_NOT_FOUND: already off
                return Err(format!("registry error {rc}"));
            }
        }
    }
    Ok(())
}

/// Every second while quiet_background is on: the Roblox window in front plays normally, the others are
/// muted and get low CPU priority. Turning it off restores everything once.
fn quiet_tick(state: &AppState, n: u64) {
    use std::sync::atomic::Ordering;
    let on = state.quiet.load(Ordering::Relaxed);
    let Ok(mut front) = state.quiet_front.lock() else { return };
    if !on && front.is_none() {
        return;
    }
    let pids: Vec<u32> = state
        .clients
        .lock()
        .map(|c| c.iter().filter(|c| grid::pid_alive(c.pid)).map(|c| c.pid).collect())
        .unwrap_or_default();
    if !on {
        for &p in &pids {
            let _ = background::set_muted(p, false);
            let _ = background::set_low_priority(p, false);
        }
        *front = None;
        return;
    }
    // only Roblox windows count as "in front"; clicking the app itself keeps the last one
    let fg = grid::foreground_pid().filter(|p| pids.contains(p));
    let want = fg.or(*front).unwrap_or(0);
    if *front == Some(want) {
        // every 10 s: catch clients launched since, or whose audio session appeared late
        // (set_muted = COM init + session enumeration, too heavy to run every second per client)
        if n % 10 == 0 {
            for &p in pids.iter().filter(|&&p| p != want) {
                let _ = background::set_muted(p, true);
                let _ = background::set_low_priority(p, true);
            }
        }
        return;
    }
    for &p in &pids {
        let bg = p != want;
        let _ = background::set_muted(p, bg);
        let _ = background::set_low_priority(p, bg);
    }
    *front = Some(want);
}

/// Ends session timers of clients that died and logs them ("ended").
fn session_tick(state: &AppState) {
    let ended: Vec<(u32, u64, Duration)> = {
        let Ok(mut s) = state.sessions.lock() else { return };
        let dead: Vec<u32> = s.pids().into_iter().filter(|&p| !grid::pid_alive(p)).collect();
        dead.into_iter().filter_map(|p| s.end(p).map(|(u, d)| (p, u, d))).collect()
    };
    for (_, uid, d) in ended {
        let name = state
            .session
            .lock()
            .ok()
            .and_then(|s| s.accounts.iter().find(|a| a.user_id == uid).map(|a| a.name.clone()))
            .unwrap_or_else(|| "Roblox".into());
        log_event(state, Some(uid), &name, "ended", format!("Played {}", fmt_dur(d)));
    }
}

#[tauri::command]
fn show_main(app: tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        let _ = app.emit("window_shown", ());
    }
}

/// Tray icon: left click opens the app; menu has Open / Switcher bar / Quit (Quit also closes Roblox).
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let open = MenuItem::with_id(app, "open", "Open Krab's Account Manager", true, None::<&str>)?;
    let sw = MenuItem::with_id(app, "switcher", "Switcher bar", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit (closes Roblox)", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sw, &quit])?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Krab's Account Manager")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_main(app.clone()),
            "switcher" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = toggle_switcher(app).await;
                });
            }
            "quit" => {
                app.state::<AppState>().quitting.store(true, std::sync::atomic::Ordering::Relaxed);
                match app.get_webview_window("main") {
                    Some(w) => {
                        let _ = w.close(); // runs the normal close path: undock + close Roblox
                    }
                    None => app.exit(0),
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle().clone());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

/// Opens or closes the small always-on-top account switcher bar.
/// async: building a webview inside a sync command deadlocks on Windows (WebView2).
#[tauri::command]
async fn toggle_switcher(app: tauri::AppHandle) -> Result<bool, String> {
    if let Some(w) = app.get_webview_window("switcher") {
        let _ = w.close();
        return Ok(false);
    }
    WebviewWindowBuilder::new(&app, "switcher", WebviewUrl::App("switcher.html".into()))
        .title("Krab switcher")
        .inner_size(420.0, 64.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
fn switcher_resize(width: f64, app: tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("switcher") {
        let _ = w.set_size(tauri::LogicalSize::new(width.clamp(160.0, 900.0), 64.0));
    }
}

/// (Re)registers the global hotkeys from settings; each press emits a "hotkey" event with its action.
/// Returns the ones Windows refused, e.g. (action, "already taken by another app").
fn start_hotkeys(app: &tauri::AppHandle) -> Vec<(String, String)> {
    let st = settings::load(&settings::settings_file());
    let mut failed = Vec::new();
    let mut binds = Vec::new();
    for b in st.hotkeys.iter().filter(|b| !b.keys.trim().is_empty()) {
        match hotkeys::parse(&b.keys) {
            Ok(h) => binds.push((b.action.clone(), h)),
            Err(e) => failed.push((b.action.clone(), e)),
        }
    }
    let state = app.state::<AppState>();
    let Ok(mut slot) = state.hotkeys.lock() else { return failed };
    *slot = None; // stop the old thread (unregisters) before registering again
    if binds.is_empty() {
        return failed;
    }
    let h = app.clone();
    match hotkeys::Hotkeys::start(binds, move |action| {
        let _ = h.emit("hotkey", action);
    }) {
        Ok((hk, refused)) => {
            *slot = Some(hk);
            failed.extend(refused);
        }
        Err(e) => failed.push(("all".into(), e)),
    }
    failed
}

#[tauri::command]
fn apply_hotkeys(app: tauri::AppHandle) -> Vec<(String, String)> {
    start_hotkeys(&app)
}

/// Every second: quiet mode; every 2 s: session timers + relaunch auto-rejoin accounts whose client died
/// (policy in rejoin.rs), one at a time.
async fn rejoin_loop(app: tauri::AppHandle) {
    let mut n = 0u64;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = app.state::<AppState>();
        n += 1;
        quiet_tick(&state, n);
        if n % 2 != 0 {
            continue;
        }
        session_tick(&state);
        // hold while locked (no cookies) or while another launch runs
        let hold = state.session.lock().map(|s| s.password.is_none() || s.busy).unwrap_or(true);
        let due = state.rejoin.lock().map(|mut r| r.on_poll(Instant::now(), grid::pid_alive, hold)).unwrap_or_default();
        for (uid, _) in due {
            let acct = state.session.lock().ok().and_then(|s| s.accounts.iter().find(|a| a.user_id == uid).cloned());
            let target = state.targets.lock().ok().and_then(|t| t.get(&uid).cloned());
            let (Some(a), Some(t)) = (acct, target) else {
                if let Ok(mut r) = state.rejoin.lock() {
                    r.untrack(uid);
                }
                continue;
            };
            let Ok(_busy) = BusyGuard::new(&state.session) else {
                if let Ok(mut r) = state.rejoin.lock() {
                    r.failed(uid, Instant::now());
                }
                continue;
            };
            let _ = app.emit("status", format!("Rejoining {}…", a.name));
            let res = launch_one(&state, &a, &t, 30).await;
            let ok = matches!(res, Ok(Some(_)));
            let gave_up = if let Ok(mut r) = state.rejoin.lock() {
                match res {
                    Ok(Some(pid)) => r.launched(uid, pid, Instant::now()),
                    _ => r.failed(uid, Instant::now()),
                }
                r.watches().iter().any(|w| w.user_id == uid && w.gave_up)
            } else {
                false
            };
            log_event(&state, Some(uid), &a.name, if ok { "rejoin" } else { "rejoin_failed" }, describe(&t));
            if gave_up {
                log_event(&state, Some(uid), &a.name, "gave_up", "Too many crashes in 10 minutes".into());
            }
            let _ = app.emit("rejoined", a.name.clone());
            let _ = app.emit("status", "Ready");
        }
    }
}

#[tauri::command]
async fn change_password(old_password: String, new_password: String, state: State<'_, AppState>) -> Result<(), String> {
    let _busy = BusyGuard::new(&state.session)?;
    if new_password.chars().count() < MIN_PASSWORD {
        return Err(format!("Password must be at least {MIN_PASSWORD} characters"));
    }
    if new_password == old_password {
        return Err("New password must differ from the current one".into());
    }
    // check, save and swap under one lock so lock/remove can't interleave and lose data
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    if !s.can_save {
        return Err("Saving is disabled because loading failed".into());
    }
    if s.password.as_deref() != Some(old_password.as_str()) {
        return Err("Current password is wrong".into());
    }
    store::save_accounts(&s.accounts, &new_password, &store::accounts_file()).map_err(|e| e.to_string())?;
    s.password = Some(new_password);
    Ok(())
}

#[tauri::command]
async fn reset_all(state: State<'_, AppState>) -> Result<(), String> {
    let mut s = state.session.lock().map_err(|e| e.to_string())?;
    if s.password.is_some() || s.busy {
        return Err("Lock first".into());
    }
    // the file is encrypted with the forgotten password, so nothing in it is recoverable anyway
    match std::fs::remove_file(store::accounts_file()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    *s = Session::default();
    dropcfg::wipe(); // the Discord webhook is a secret too
    drops::wipe();
    Ok(())
}

#[derive(Serialize)]
struct UpdateInfo {
    version: String,
    notes: String,
}

/// Asks the release server (GitHub latest.json) for a newer signed build.
#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Result<Option<UpdateInfo>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let u = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    Ok(u.map(|u| UpdateInfo { version: u.version, notes: u.body.unwrap_or_default() }))
}

/// Downloads the signed installer, runs it (the app exits and the installer relaunches it).
/// Roblox keeps running: windows are undocked first so they don't hang on to a dead owner.
#[tauri::command]
async fn install_update(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let u = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let u = u.ok_or("You're already on the newest version")?;
    // "update_progress" {stage, done, total} drives the themed progress screen; throttled to ~10/s
    #[derive(Serialize, Clone)]
    struct Progress {
        stage: &'static str,
        done: u64,
        total: Option<u64>,
    }
    let (mut done, mut last) = (0u64, Instant::now() - Duration::from_secs(1));
    let a = app.clone();
    let _ = app.emit("update_progress", Progress { stage: "downloading", done: 0, total: None });
    let bytes = u
        .download(
            move |chunk, total| {
                done += chunk as u64;
                if last.elapsed() >= Duration::from_millis(100) || total == Some(done) {
                    last = Instant::now();
                    let _ = a.emit("update_progress", Progress { stage: "downloading", done, total });
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("update_progress", Progress { stage: "installing", done: bytes.len() as u64, total: Some(bytes.len() as u64) });
    undock_all_inner(&state);
    u.install(bytes).map_err(|e| e.to_string())?;
    app.restart();
}

pub fn run() {
    let multi_warning = roblox::enable_multi_instance().err();
    grid::recover_all(); // un-strand windows a crashed previous run left docked
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            clients: Mutex::new(Vec::new()),
            layout: Mutex::new(Vec::new()),
            session: Mutex::new(Session::default()),
            client: reqwest::Client::new(),
            multi_warning,
            rejoin: Mutex::new(rejoin::Rejoiner::new()),
            targets: Mutex::new(HashMap::new()),
            hotkeys: Mutex::new(None),
            history: Mutex::new(history::History::load(&history::history_file())),
            sessions: Mutex::new(history::Sessions::default()),
            app: std::sync::OnceLock::new(),
            quiet: std::sync::atomic::AtomicBool::new(settings::load(&settings::settings_file()).quiet_background),
            quiet_front: Mutex::new(None),
            quitting: std::sync::atomic::AtomicBool::new(false),
        })
        .setup(|app| {
            let h = app.handle().clone();
            let _ = app.state::<AppState>().app.set(h.clone());
            drops::start(h.clone());
            tauri::async_runtime::spawn(rejoin_loop(h));
            start_hotkeys(app.handle());
            build_tray(app)?;
            let st = settings::load(&settings::settings_file());
            if st.start_with_windows {
                let _ = set_autostart(true); // keep the Run entry pointing at the current exe
            }
            if st.start_minimized && std::env::args().any(|a| a == "--autostart") {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            Ok(())
        })
        // closing the main window quits, even if the login window is still open
        .on_window_event(|w, e| {
            if w.label() != "main" {
                return;
            }
            let app = w.app_handle();
            match e {
                tauri::WindowEvent::Destroyed => app.exit(0),
                // closing the app closes Roblox too (user's choice); undock first in case a kill is refused
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    let st = app.state::<AppState>();
                    let to_tray = settings::load(&settings::settings_file()).close_to_tray
                        && !st.quitting.load(std::sync::atomic::Ordering::Relaxed);
                    if to_tray {
                        // keep running in the tray; minimize docked Roblox so it doesn't float without the app
                        api.prevent_close();
                        park_docked(&st);
                        let _ = w.hide();
                        let _ = app.emit("window_hidden", ());
                        return;
                    }
                    undock_all_inner(&st);
                    kill_all_roblox(&st);
                    if let Some(s) = app.get_webview_window("switcher") {
                        let _ = s.close();
                    }
                }
                tauri::WindowEvent::Moved(_)
                | tauri::WindowEvent::Resized(_)
                | tauri::WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = apply(&app.state::<AppState>(), &win);
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            startup_info,
            create_password,
            unlock,
            lock,
            add_account,
            remove_account,
            launch_accounts,
            arrange_windows,
            close_all_roblox,
            get_settings,
            save_settings,
            change_password,
            reset_all,
            list_clients,
            dock_layout,
            undock_all,
            focus_client,
            close_client,
            check_update,
            install_update,
            update_account,
            account_status,
            apply_hotkeys,
            list_servers,
            avatars,
            game_info,
            export_data,
            import_data,
            get_history,
            clear_history,
            show_main,
            toggle_switcher,
            switcher_resize,
            drops::drop_feed,
            drops::test_drop_scan,
            drops::drop_clients,
            dropcfg::get_drop_config,
            dropcfg::save_drop_config,
            dropcfg::set_discord_webhook,
            dropstats::drop_stats,
            shots::drop_image,
            discord::test_discord
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
