# Takes the README's picture of OpenDeck's keys: the key grid of one profile,
# in demo mode (made-up sessions and desktop names, src\demo.rs), through the
# WebView2 DevTools Protocol. Nothing is clicked, so it works whatever window
# is in front.
# Must run outside the Claude app sandbox (use tools\outside.ps1 from Claude).
#
#   tools\screenshot.ps1 [-ProfileName Default] [-Image docs\screenshot-desktops.png] [-Width 670]
#
# OpenDeck is restarted twice: first with its window open, demo mode on and
# the DevTools port open on 127.0.0.1 (while it is open, any program on this
# computer can drive OpenDeck), then as usual (tray only), with demo mode and
# the profile shown as they were, also after a failure.
# Exits 1 when a step fails (details in dist\screenshot.log).
param(
	[string]$ProfileName = 'Default',
	[string]$Image = 'docs\screenshot-desktops.png',
	[int]$Width = 670,
	[int]$Port = 9333,
	# seconds for the plugin to draw the keys after the profile is shown
	[int]$Settle = 8
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'opendeck.ps1')
$log = Join-Path $root 'dist\screenshot.log'
New-Item -ItemType Directory -Force (Split-Path -Parent $log) | Out-Null
function Write-Log([string]$m) { Add-Content -LiteralPath $log -Value "$(Get-Date -Format 'HH:mm:ss') $m" -Encoding UTF8 }
Set-Content -LiteralPath $log -Value "$(Get-Date -Format s) screenshot ($ProfileName -> $Image)" -Encoding UTF8
if (-not [IO.Path]::IsPathRooted($Image)) { $Image = Join-Path $root $Image }
$demo = Join-Path $env:LOCALAPPDATA 'AgentJ\demo'
$hadDemo = Test-Path -LiteralPath $demo

# --- a minimal DevTools Protocol client: one page, one call at a time -------
$script:ws = $null
$script:id = 0
function Connect-Cdp {
	$deadline = (Get-Date).AddSeconds(30)
	while ($true) {
		$page = $null
		try {
			$page = Invoke-RestMethod "http://127.0.0.1:$Port/json/list" |
				Where-Object { $_.type -eq 'page' -and $_.url -like 'http://tauri.localhost/*' } | Select-Object -First 1
		}
		catch {}
		if ($page) { break }
		if ((Get-Date) -gt $deadline) { throw "OpenDeck's DevTools port $Port did not answer" }
		Start-Sleep -Milliseconds 500
	}
	$script:ws = New-Object System.Net.WebSockets.ClientWebSocket
	$script:ws.ConnectAsync([uri]$page.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
}
function Invoke-Cdp([string]$Method, [hashtable]$Params = @{}) {
	$script:id++
	$json = @{ id = $script:id; method = $Method; params = $Params } | ConvertTo-Json -Depth 10 -Compress
	$bytes = [Text.Encoding]::UTF8.GetBytes($json)
	$script:ws.SendAsync([ArraySegment[byte]]::new($bytes), 'Text', $true, [Threading.CancellationToken]::None).Wait()
	$buffer = New-Object byte[] 65536
	while ($true) {
		$ms = New-Object IO.MemoryStream
		do {
			$r = $script:ws.ReceiveAsync([ArraySegment[byte]]::new($buffer), [Threading.CancellationToken]::None).Result
			$ms.Write($buffer, 0, $r.Count)
		} until ($r.EndOfMessage)
		$o = [Text.Encoding]::UTF8.GetString($ms.ToArray()) | ConvertFrom-Json
		if ($o.id -eq $script:id) {
			if ($o.error) { throw "$Method failed: $($o.error.message)" }
			return $o.result
		}
	}
}
function Invoke-Js([string]$Expression) {
	$r = Invoke-Cdp 'Runtime.evaluate' @{ expression = $Expression; returnByValue = $true; awaitPromise = $true }
	if ($r.exceptionDetails) { throw "script failed: $($r.exceptionDetails.text)" }
	$r.result.value
}
# Shows profile $name on the device shown, as choosing it in the window's
# Profile list does; returns the profile shown before.
function Select-Profile([string]$name) {
	$want = ConvertTo-Json $name
	$r = Invoke-Js @"
(() => {
	const select = [...document.querySelectorAll('select')].find(s => [...s.options].some(o => o.value === $want));
	if (!select) return null;
	const before = select.value;
	if (before !== $want) { select.value = $want; select.dispatchEvent(new Event('change', { bubbles: true })); }
	return before;
})()
"@
	if ($null -eq $r) { throw "OpenDeck has no profile named $name" }
	$r
}

$failed = $false
$before = $null
try {
	Stop-OpenDeck
	New-Item -ItemType File -Force $demo | Out-Null
	$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port"
	Start-Process -FilePath $opendeck
	Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
	Write-Log "started OpenDeck with demo mode and the DevTools port $Port"

	Connect-Cdp
	# the window fills in once OpenDeck has found the device and read which
	# profile it shows
	$want = ConvertTo-Json $ProfileName
	$ready = "!!document.querySelector('[role=rowgroup]') && [...document.querySelectorAll('select')].some(s => s.value && [...s.options].some(o => o.value === $want))"
	$deadline = (Get-Date).AddSeconds(30)
	while (-not (Invoke-Js $ready)) {
		if ((Get-Date) -gt $deadline) { throw 'no key grid in the window' }
		Start-Sleep -Milliseconds 500
	}
	$before = Select-Profile $ProfileName
	Write-Log "showing $ProfileName (was $before)"
	Start-Sleep -Seconds $Settle

	$rect = Invoke-Js "(() => { const r = document.querySelector('[role=rowgroup]').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()"
	$shot = Invoke-Cdp 'Page.captureScreenshot' @{
		format = 'png'
		clip   = @{ x = $rect[0]; y = $rect[1]; width = $rect[2]; height = $rect[3]; scale = 1 }
	}
	Add-Type -AssemblyName System.Drawing
	$full = [Drawing.Image]::FromStream((New-Object IO.MemoryStream (, [Convert]::FromBase64String($shot.data))))
	$height = [int][Math]::Round($full.Height * $Width / $full.Width)
	$small = New-Object Drawing.Bitmap $Width, $height
	$g = [Drawing.Graphics]::FromImage($small)
	$g.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
	$g.DrawImage($full, 0, 0, $Width, $height)
	$g.Dispose()
	$small.Save($Image, [Drawing.Imaging.ImageFormat]::Png)
	$small.Dispose(); $full.Dispose()
	Write-Log "wrote $Image ($Width x $height, from $($rect[2]) x $($rect[3]) at the window's scale)"
}
catch {
	$failed = $true
	Write-Log "ERROR: $_"
}
finally {
	# back as it was: the profile shown, demo mode, OpenDeck without the port
	if ($before -and $before -ne $ProfileName) {
		try { $null = Select-Profile $before; Start-Sleep -Seconds 1 } catch { Write-Log "could not show $before again: $_" }
	}
	if ($script:ws) { $script:ws.Dispose() }
	Stop-OpenDeck
	if (-not $hadDemo) { Remove-Item -LiteralPath $demo -Force -ErrorAction SilentlyContinue }
	try {
		Start-Process -FilePath $opendeck -ArgumentList '--hide'
		Write-Log 'started OpenDeck as usual'
	}
	catch {
		$failed = $true
		Write-Log "ERROR: could not start OpenDeck: $_"
	}
}
if ($failed) { Write-Log 'FAILED'; exit 1 }
Write-Log 'OK'
