# Takes the README's picture of OpenDeck's keys: the key grid of one profile,
# in demo mode (made-up sessions and desktop names, src\demo.rs), through the
# WebView2 DevTools Protocol. Nothing is clicked, so it works whatever window
# is in front. Deploy the plugin first (tools\deploy.ps1): the picture is
# saved only once every AgentJ key on the profile shows an image the plugin
# drew in demo mode (src\render.rs, DEMO_MARK).
# Must run outside the Claude app sandbox (use tools\outside.ps1 from Claude).
#
#   tools\screenshot.ps1 [-ProfileName Default] [-Image docs\screenshot-desktops.png] [-Width 670]
#
# OpenDeck is restarted twice: first with its window open, demo mode on and
# the DevTools port open on 127.0.0.1 (while it is open, any program on this
# computer can drive OpenDeck), then as usual (tray only), with demo mode and
# the profile shown as they were, also after a failure.
# Exits 1 when a step fails, putting things back included (details in
# dist\screenshot.log); the picture is then left as it was: the new one
# replaces it only after everything is back.
param(
	[string]$ProfileName = 'Default',
	[string]$Image = 'docs\screenshot-desktops.png',
	[int]$Width = 670,
	[int]$Port = 9333,
	# seconds to wait for the window, and then for the demo keys
	[int]$Wait = 30
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'opendeck.ps1')
$log = Join-Path $root 'dist\screenshot.log'
New-Item -ItemType Directory -Force (Split-Path -Parent $log) | Out-Null
# never throws: a log that cannot be written must not stop putting things back
function Write-Log([string]$m) { try { Add-Content -LiteralPath $log -Value "$(Get-Date -Format 'HH:mm:ss') $m" -Encoding UTF8 } catch {} }
Set-Content -LiteralPath $log -Value "$(Get-Date -Format s) screenshot ($ProfileName -> $Image)" -Encoding UTF8
if (-not [IO.Path]::IsPathRooted($Image)) { $Image = Join-Path $root $Image }
$demo = Join-Path $env:LOCALAPPDATA 'AgentJ\demo'
$debugVariable = 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'

# --- a minimal DevTools Protocol client: one page, one call at a time -------
# Every network step has its own time limit, so that a WebView2 that stops
# answering cannot keep the script, and the port, from getting to `finally`.
$script:ws = $null
$script:id = 0
function Wait-Task($task, [int]$seconds, [string]$what) {
	if (-not $task.Wait([TimeSpan]::FromSeconds($seconds))) { throw "$what took over $seconds s" }
	$task
}
function New-Limit([int]$seconds) { (New-Object Threading.CancellationTokenSource ([TimeSpan]::FromSeconds($seconds))).Token }
# Whether anything still listens on the port (a WebView2 that stopped
# answering included), or answers on it.
function Test-DebugPort {
	$listening = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() | Where-Object { $_.Port -eq $Port }
	if ($listening) { return $true }
	try { $null = Invoke-RestMethod "http://127.0.0.1:$Port/json/version" -TimeoutSec 2; $true } catch { $false }
}
function Connect-Cdp {
	$deadline = (Get-Date).AddSeconds($Wait)
	while ($true) {
		$page = $null
		try {
			# foreach, not the pipeline: Windows PowerShell passes the list on
			# as one array
			foreach ($target in (Invoke-RestMethod "http://127.0.0.1:$Port/json/list" -TimeoutSec 3)) {
				if ($target.type -eq 'page' -and $target.url -like 'http://tauri.localhost/*') { $page = $target; break }
			}
		}
		catch {}
		if ($page) { break }
		if ((Get-Date) -gt $deadline) { throw "OpenDeck's DevTools port $Port did not answer" }
		Start-Sleep -Milliseconds 500
	}
	$script:ws = New-Object System.Net.WebSockets.ClientWebSocket
	$null = Wait-Task $script:ws.ConnectAsync([uri]$page.webSocketDebuggerUrl, (New-Limit 10)) 10 'connecting to DevTools'
}
function Invoke-Cdp([string]$Method, [hashtable]$Params = @{}, [int]$Seconds = 20) {
	$script:id++
	$json = @{ id = $script:id; method = $Method; params = $Params } | ConvertTo-Json -Depth 10 -Compress
	$bytes = [Text.Encoding]::UTF8.GetBytes($json)
	$limit = New-Limit $Seconds
	$null = Wait-Task $script:ws.SendAsync([ArraySegment[byte]]::new($bytes), 'Text', $true, $limit) $Seconds $Method
	$buffer = New-Object byte[] 65536
	while ($true) {
		$ms = New-Object IO.MemoryStream
		do {
			$r = (Wait-Task $script:ws.ReceiveAsync([ArraySegment[byte]]::new($buffer), $limit) $Seconds $Method).Result
			if ($r.MessageType -eq 'Close') { throw "DevTools closed the connection during $Method" }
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
# The AgentJ keys on the devices showing $ProfileName, as OpenDeck holds
# them: how many there are, and how many show an image drawn in demo mode.
# The window draws on a canvas, so the images are read from OpenDeck itself.
function Get-DemoKeys {
	$want = ConvertTo-Json $ProfileName
	Invoke-Js @"
(async () => {
	const invoke = window.__TAURI_INTERNALS__.invoke;
	const text = (url) => {
		if (!url) return '';
		if (url.startsWith('data:image/svg+xml;base64,')) return atob(url.slice(url.indexOf(',') + 1));
		if (url.startsWith('data:image/svg+xml,')) return decodeURIComponent(url.slice(url.indexOf(',') + 1));
		return '';
	};
	let shown = 0, keys = 0, demo = 0;
	for (const device of Object.keys(await invoke('get_devices'))) {
		const profile = await invoke('get_selected_profile', { device });
		if (!profile || profile.id !== $want) continue;
		shown++;
		for (const key of profile.keys) {
			if (!key || !key.action.uuid.startsWith('io.github.mega-gorilla.agentj.')) continue;
			keys++;
			const state = key.states[key.current_state] || key.states[0];
			if (text(state && state.image).includes('<!--agentj:demo-->')) demo++;
		}
	}
	return [shown, keys, demo];
})()
"@
}
# The profile each device shows, as OpenDeck holds it: device -> profile.
function Get-ShownProfiles {
	# an object, not a list of pairs: PowerShell would unroll a list of one
	$byDevice = Invoke-Js @"
(async () => {
	const invoke = window.__TAURI_INTERNALS__.invoke;
	const out = {};
	for (const device of Object.keys(await invoke('get_devices'))) {
		const profile = await invoke('get_selected_profile', { device });
		out[device] = profile ? profile.id : '';
	}
	return out;
})()
"@
	$shown = @{}
	foreach ($p in $byDevice.PSObject.Properties) { $shown[$p.Name] = [string]$p.Value }
	if ($shown.Count -eq 0) { throw 'OpenDeck has no device' }
	$shown
}
# The window's picture of the key grid, as a PNG in base64.
function Get-GridShot {
	$rect = Invoke-Js "(() => { const r = document.querySelector('[role=rowgroup]').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()"
	$shot = Invoke-Cdp 'Page.captureScreenshot' @{
		format = 'png'
		clip   = @{ x = $rect[0]; y = $rect[1]; width = $rect[2]; height = $rect[3]; scale = 1 }
	}
	$shot.data
}
function Test-AllDemo($counts) { $counts[0] -gt 0 -and $counts[1] -gt 0 -and $counts[2] -eq $counts[1] }

$failed = $false
$before = $null
$profilesBefore = $null
$createdDemo = $false
$temporary = $null
$debugBefore = [Environment]::GetEnvironmentVariable($debugVariable, 'Process')
try {
	Stop-OpenDeck
	# an existing demo file is left as it is, and in place afterwards
	if (-not (Test-Path -LiteralPath $demo)) {
		New-Item -ItemType File $demo | Out-Null
		$createdDemo = $true
	}
	# The port goes only to the OpenDeck started here: the variable is put
	# back before anything else can start.
	try {
		[Environment]::SetEnvironmentVariable($debugVariable, "--remote-debugging-port=$Port", 'Process')
		Start-Process -FilePath $opendeck
	}
	finally {
		[Environment]::SetEnvironmentVariable($debugVariable, $debugBefore, 'Process')
	}
	Write-Log "started OpenDeck with demo mode and the DevTools port $Port"

	Connect-Cdp
	# the window fills in once OpenDeck has found the device and read which
	# profile it shows
	$want = ConvertTo-Json $ProfileName
	$ready = "!!document.querySelector('[role=rowgroup]') && [...document.querySelectorAll('select')].some(s => s.value && [...s.options].some(o => o.value === $want))"
	$deadline = (Get-Date).AddSeconds($Wait)
	while (-not (Invoke-Js $ready)) {
		if ((Get-Date) -gt $deadline) { throw 'no key grid in the window' }
		Start-Sleep -Milliseconds 500
	}
	$profilesBefore = Get-ShownProfiles
	$before = Select-Profile $ProfileName
	Write-Log "showing $ProfileName (was $before)"

	# Save nothing until every AgentJ key shows a demo image: before that the
	# window may still show real names from before.
	$deadline = (Get-Date).AddSeconds($Wait)
	while (-not (Test-AllDemo ($counts = Get-DemoKeys))) {
		if ((Get-Date) -gt $deadline) { throw "the keys did not all turn to demo images (devices, AgentJ keys, demo images: $($counts -join ', '))" }
		Start-Sleep -Milliseconds 500
	}
	Write-Log "all $($counts[1]) AgentJ keys show demo images"
	# The window draws them on canvases a moment later: take the picture once
	# two taken a second apart are the same, so that it shows what OpenDeck
	# holds and not what the canvases showed before.
	$deadline = (Get-Date).AddSeconds($Wait)
	$data = Get-GridShot
	while ($true) {
		Start-Sleep -Seconds 1
		$again = Get-GridShot
		if ($again -eq $data) { break }
		if ((Get-Date) -gt $deadline) { throw 'the window kept changing' }
		$data = $again
	}
	# and still all demo once it is taken
	if (-not (Test-AllDemo ($counts = Get-DemoKeys))) { throw "a key left demo mode while the picture was taken ($($counts -join ', '))" }
	Write-Log 'the window shows the demo images and holds still'

	Add-Type -AssemblyName System.Drawing
	$full = [Drawing.Image]::FromStream((New-Object IO.MemoryStream (, [Convert]::FromBase64String($data))))
	$height = [int][Math]::Round($full.Height * $Width / $full.Width)
	$small = New-Object Drawing.Bitmap $Width, $height
	$g = [Drawing.Graphics]::FromImage($small)
	$g.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
	$g.DrawImage($full, 0, 0, $Width, $height)
	$g.Dispose()
	# beside the picture, under a name of its own; it takes the picture's
	# place only once everything is back (below)
	$temporary = Join-Path (Split-Path -Parent $Image) ("screenshot-" + [guid]::NewGuid().ToString('N') + '.png')
	$small.Save($temporary, [Drawing.Imaging.ImageFormat]::Png)
	Write-Log "took the picture ($Width x $height, from $($full.Width) x $($full.Height))"
	$small.Dispose(); $full.Dispose()
}
catch {
	$failed = $true
	Write-Log "ERROR: $_"
}
finally {
	# Back as it was: the profile shown, demo mode, OpenDeck without the port.
	# Each step is tried on its own; any that fails makes the run fail.
	# The profile: chosen again, then read back from OpenDeck until every
	# device shows what it showed before.
	$restoreProfiles = $profilesBefore -and $before -and $before -ne $ProfileName
	if ($restoreProfiles) {
		try {
			if (-not $script:ws) { throw 'no connection to the window' }
			$null = Select-Profile $before
			$deadline = (Get-Date).AddSeconds(10)
			while ($true) {
				$now = Get-ShownProfiles
				$wrong = @($profilesBefore.Keys | Where-Object { $now[$_] -ne $profilesBefore[$_] })
				if ($wrong.Count -eq 0) { break }
				if ((Get-Date) -gt $deadline) { throw "a device still shows another profile than before ($($wrong.Count))" }
				Start-Sleep -Milliseconds 500
			}
			Write-Log "showing $before again"
		}
		catch { $failed = $true; Write-Log "ERROR: could not show $before again: $_" }
	}
	if ($script:ws) { try { $script:ws.Dispose() } catch {} }
	try { Stop-OpenDeck } catch { $failed = $true; Write-Log "ERROR: could not stop OpenDeck: $_" }
	# and as OpenDeck stored it, which is what it shows when it starts again
	if ($restoreProfiles) {
		foreach ($device in $profilesBefore.Keys) {
			try {
				$stored = (Get-Content -Raw -LiteralPath (Join-Path $env:APPDATA "opendeck\profiles\$device.json") | ConvertFrom-Json).selected_profile
				if ($stored -ne $profilesBefore[$device]) { throw "stored $stored" }
			}
			catch { $failed = $true; Write-Log "ERROR: a device's stored profile is not the one from before: $_" }
		}
	}
	if ($createdDemo) {
		try { Remove-Item -LiteralPath $demo -Force } catch { Write-Log "ERROR: $_" }
		if (Test-Path -LiteralPath $demo) { $failed = $true; Write-Log "ERROR: demo mode is still on ($demo)" }
	}
	[Environment]::SetEnvironmentVariable($debugVariable, $debugBefore, 'Process')
	if (Test-DebugPort) { $failed = $true; Write-Log "ERROR: the DevTools port $Port still answers after stopping OpenDeck" }
	try {
		Start-Process -FilePath $opendeck -ArgumentList '--hide'
		Write-Log 'started OpenDeck as usual'
		Start-Sleep -Seconds 3
		if (Test-DebugPort) { $failed = $true; Write-Log "ERROR: the DevTools port $Port answers on OpenDeck started as usual" }
	}
	catch {
		$failed = $true
		Write-Log "ERROR: could not start OpenDeck: $_"
	}
}
# The new picture takes the place of the old one only now; on any failure it
# is thrown away and the old one stays. Replace keeps the old one until the
# new one is in place.
if ($temporary -and (Test-Path -LiteralPath $temporary)) {
	if ($failed) {
		Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
	}
	else {
		try {
			if (Test-Path -LiteralPath $Image) {
				$backup = "$temporary.old"
				[IO.File]::Replace($temporary, $Image, $backup)
				Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
			}
			else {
				[IO.File]::Move($temporary, $Image)
			}
			Write-Log "wrote $Image"
		}
		catch {
			$failed = $true
			Write-Log "ERROR: could not put the picture in place: $_"
			Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
		}
	}
}
if ($failed) { Write-Log 'FAILED'; exit 1 }
Write-Log 'OK'
