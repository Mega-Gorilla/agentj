# Stopping OpenDeck, for the tools that restart it (deploy.ps1, screenshot.ps1).
# Dot-source it: . "$PSScriptRoot\opendeck.ps1"

$opendeck = Join-Path $env:LOCALAPPDATA 'OpenDeck\opendeck.exe'

function Get-OpenDeckWebView {
	Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -match 'opendeck' }
}

# Stops OpenDeck and the plugin, and waits until they are gone.
function Stop-OpenDeck {
	Get-Process -Name opendeck*, agentj -ErrorAction SilentlyContinue | Stop-Process -Force
	$deadline = (Get-Date).AddSeconds(10)
	while ((Get-Process -Name opendeck*, agentj -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
	# OpenDeck draws the keys in a WebView2 window, whose helper processes
	# outlive it for a moment. Starting OpenDeck again while they are still
	# going has once left it with the buttons working and nothing drawn on
	# the keys, so wait for them, and end any that stay.
	$deadline = (Get-Date).AddSeconds(5)
	while ((Get-OpenDeckWebView) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
	Get-OpenDeckWebView | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
	Start-Sleep -Milliseconds 500
}
