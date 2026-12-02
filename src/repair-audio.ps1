$ErrorActionPreference = 'SilentlyContinue'
# The fix that works on the owner's PC, step for step: force only Windows Audio (Audiosrv) closed, start Windows'
# audio services again, then start the audio services that are set to start automatically.
# AudioEndpointBuilder and the driver services are never stopped, so the other devices stay connected. (The old
# repair stopped every audio service, which disconnected everything.)
$p = (Get-CimInstance Win32_Service -Filter "Name='Audiosrv'").ProcessId
if ($p -gt 0) { Stop-Process -Id $p -Force }
Start-Sleep -Seconds 3
Start-Service AudioEndpointBuilder, Audiosrv -EA 0
Get-Service AudioEndpointBuilder, Audiosrv -DependentServices | Where-Object StartType -eq 'Automatic' | Start-Service -EA 0

# Wait (up to 15 seconds) until both are running, so Atlas Voice only reopens once the fix has worked.
for ($t = 0; $t -lt 15; $t++) {
  if ((Get-Service AudioEndpointBuilder).Status -eq 'Running' -and (Get-Service Audiosrv).Status -eq 'Running') { exit 0 }
  Start-Sleep -Seconds 1
  Start-Service AudioEndpointBuilder, Audiosrv -EA 0
}
exit 1
