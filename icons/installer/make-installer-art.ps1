# Generates NSIS sidebar.bmp (164x314) and header.bmp (150x57). Re-run: powershell -File make-installer-art.ps1 [-Preview <dir>]
param([string]$Preview = "")
Add-Type -AssemblyName System.Drawing
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$logoPath = Join-Path $here "..\..\ui\img\logo.png"
$logo = [System.Drawing.Image]::FromFile((Resolve-Path $logoPath))
$S = 4  # supersample factor
function C($hex,$a=255){ $c=[System.Drawing.ColorTranslator]::FromHtml($hex); [System.Drawing.Color]::FromArgb($a,$c.R,$c.G,$c.B) }
function NewCanvas($w,$h){
  $b = New-Object System.Drawing.Bitmap ($w*$S),($h*$S),([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [System.Drawing.Graphics]::FromImage($b)
  $g.SmoothingMode='AntiAlias'; $g.InterpolationMode='HighQualityBicubic'; $g.PixelOffsetMode='HighQuality'; $g.TextRenderingHint='AntiAlias'
  $g.ScaleTransform($S,$S)
  ,@($b,$g)
}
function Glow($g,$cx,$cy,$r,$hex,$alpha){
  $p = New-Object System.Drawing.Drawing2D.GraphicsPath; $p.AddEllipse($cx-$r,$cy-$r,2*$r,2*$r)
  $br = New-Object System.Drawing.Drawing2D.PathGradientBrush $p
  $br.CenterColor = C $hex $alpha; $br.SurroundColors = @(C $hex 0); $br.CenterPoint = [System.Drawing.PointF]::new($cx,$cy)
  $g.FillEllipse($br,$cx-$r,$cy-$r,2*$r,2*$r)
}
function Shards($g,$w,$h,$seed){
  $rnd = New-Object System.Random $seed
  for($i=0;$i -lt 14;$i++){
    $x=$rnd.Next(0,$w); $y=$rnd.Next(0,$h); $s=$rnd.Next(18,60)
    $pts=[System.Drawing.PointF[]]@([System.Drawing.PointF]::new($x,$y),[System.Drawing.PointF]::new($x+$s,$y+$rnd.Next(-10,20)),[System.Drawing.PointF]::new($x+$rnd.Next(0,$s),$y+$s))
    $br = New-Object System.Drawing.SolidBrush (C '#a855f7' $rnd.Next(5,14)); $g.FillPolygon($br,$pts)
  }
}
function Grain($g,$w,$h,$seed){
  $rnd = New-Object System.Random $seed
  for($i=0;$i -lt ($w*$h/14);$i++){
    $br = New-Object System.Drawing.SolidBrush (C '#ffffff' $rnd.Next(3,9)); $g.FillRectangle($br,$rnd.Next(0,$w),$rnd.Next(0,$h),1,1)
  }
}
function Save($b,$w,$h,$name){
  $o = New-Object System.Drawing.Bitmap $w,$h,([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [System.Drawing.Graphics]::FromImage($o); $g.InterpolationMode='HighQualityBicubic'; $g.PixelOffsetMode='HighQuality'; $g.SmoothingMode='HighQuality'
  $g.DrawImage($b,0,0,$w,$h); $g.Dispose()
  $o.Save((Join-Path $here "$name.bmp"),[System.Drawing.Imaging.ImageFormat]::Bmp)
  if($Preview){ New-Item -ItemType Directory -Force $Preview | Out-Null
    $p = New-Object System.Drawing.Bitmap ($w*2),($h*2)
    $pg=[System.Drawing.Graphics]::FromImage($p); $pg.InterpolationMode='HighQualityBicubic'; $pg.DrawImage($o,0,0,$w*2,$h*2); $pg.Dispose()
    $p.Save((Join-Path $Preview "$name-2x.png"),[System.Drawing.Imaging.ImageFormat]::Png); $p.Dispose() }
  $o.Dispose()
}
function RoundRect($x,$y,$w,$h,$r){
  $p = New-Object System.Drawing.Drawing2D.GraphicsPath
  $p.AddArc($x,$y,2*$r,2*$r,180,90); $p.AddArc($x+$w-2*$r,$y,2*$r,2*$r,270,90)
  $p.AddArc($x+$w-2*$r,$y+$h-2*$r,2*$r,2*$r,0,90); $p.AddArc($x,$y+$h-2*$r,2*$r,2*$r,90,90); $p.CloseFigure(); $p
}
function Text($g,$t,$size,$hex,$cx,$y,$style='Bold'){
  $f = New-Object System.Drawing.Font 'Segoe UI Semibold',$size,([System.Drawing.FontStyle]::$style),([System.Drawing.GraphicsUnit]::Pixel)
  $sf = New-Object System.Drawing.StringFormat; $sf.Alignment='Center'
  $g.DrawString($t,$f,(New-Object System.Drawing.SolidBrush (C $hex)),$cx,$y,$sf)
}

# ---- sidebar 164x314
$W=164;$H=314
$r = NewCanvas $W $H; $b=$r[0]; $g=$r[1]
$lg = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.Rectangle]::new(0,0,$W,$H)),(C '#1a0f2e'),(C '#07050c'),([single]75)
$g.FillRectangle($lg,0,0,$W,$H)
Shards $g $W $H 7
Glow $g 82 95 120 '#7c3aed' 150
Glow $g 82 95 70 '#a855f7' 110
Glow $g 150 300 90 '#7c3aed' 70
Grain $g $W $H 3
$lp = RoundRect 34 47 96 96 18
$g.SetClip($lp); $g.DrawImage($logo,34,47,96,96); $g.ResetClip()
$pen = New-Object System.Drawing.Pen (C '#a855f7' 120),1; $g.DrawPath($pen,$lp)
Text $g "Krab's" 24 '#ffffff' 82 170
Text $g "Account Manager" 15 '#ffffff' 82 202
$ln = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.Rectangle]::new(32,0,100,2)),(C '#a855f7' 0),(C '#a855f7' 0),0
$cb = New-Object System.Drawing.Drawing2D.ColorBlend 3; $cb.Colors=@((C '#a855f7' 0),(C '#c084fc' 230),(C '#a855f7' 0)); $cb.Positions=@(0,0.5,1); $ln.InterpolationColors=$cb
$g.FillRectangle($ln,32,232,100,2)
Text $g "made with Rust" 11 '#b9a5dc' 82 284 'Regular'
Save $b $W $H "sidebar"; $g.Dispose(); $b.Dispose()

# ---- header 150x57 (left edge fades to white)
$W=150;$H=57
$r = NewCanvas $W $H; $b=$r[0]; $g=$r[1]
$g.Clear([System.Drawing.Color]::White)
Glow $g 100 28 55 '#7c3aed' 70
$px=[System.Drawing.Rectangle]::new(30,0,120,57)
$pb = New-Object System.Drawing.Drawing2D.LinearGradientBrush $px,(C '#1a0f2e'),(C '#07050c'),([single]20)
$g.FillRectangle($pb,$px)
Glow $g 108 28 50 '#7c3aed' 140
Shards $g 150 57 11
# fade left edge to white
$fb = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.Rectangle]::new(30,0,60,57)),(C '#ffffff' 255),(C '#ffffff' 0),0
$g.FillRectangle($fb,30,0,60,57)
$lp = RoundRect 100 6 44 44 9
$g.SetClip($lp); $g.DrawImage($logo,100,6,44,44); $g.ResetClip()
$pen = New-Object System.Drawing.Pen (C '#a855f7' 130),0.8; $g.DrawPath($pen,$lp)
Save $b $W $H "header"; $g.Dispose(); $b.Dispose()
$logo.Dispose()
