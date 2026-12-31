# Runs the installer's hooks on a Windows without the Visual C++ runtime and
# checks that they bring it back, then once more to check that they leave an
# installed runtime alone. Removes the machine's runtime: for CI only.
$ErrorActionPreference = "Stop"
$needed = "msvcp140", "msvcp140_1", "msvcp140_atomic_wait", "vcruntime140", "vcruntime140_1" |
  ForEach-Object { "$env:SystemRoot\System32\$_.dll" }
function Missing { @($needed | Where-Object { -not (Test-Path $_) }) }

& "${env:ProgramFiles(x86)}\NSIS\makensis.exe" /V2 "$PSScriptRoot\hooks-test.nsi"
if ($LASTEXITCODE -ne 0) { throw "makensis failed" }

Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*", "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*" |
  Where-Object { $_.DisplayName -match "Visual C\+\+.*(X64|x64)" -and $_.DisplayName -match "v14|20(15|17|19|22|26)" } |
  ForEach-Object {
    Write-Host "Removing $($_.DisplayName)"
    if ($_.PSChildName -match "^\{.*\}$" -and $_.UninstallString -match "MsiExec") {
      Start-Process msiexec.exe -ArgumentList "/x", $_.PSChildName, "/qn", "/norestart", "IGNOREDEPENDENCIES=ALL" -Wait
    } elseif ($_.QuietUninstallString) {
      Start-Process cmd.exe -ArgumentList "/c", "`"$($_.QuietUninstallString) /norestart`"" -Wait
    }
  }
# The uninstallers leave files that something is using. A file in use can still be renamed.
foreach ($file in $needed | Where-Object { Test-Path $_ }) {
  takeown.exe /F $file /A | Out-Null
  icacls.exe $file /grant "*S-1-5-32-544:F" | Out-Null
  Move-Item $file "$file.removed" -Force
}
Write-Host "Missing before: $((Missing) -join ', ')"
if ((Missing).Count -ne $needed.Count) { throw "The runtime could not be removed, so this run proves nothing" }

Start-Process "$PSScriptRoot\hooks-test.exe" -ArgumentList "/S" -Wait
if ((Missing).Count -ne 0) { throw "Still missing after the installer: $((Missing) -join ', ')" }
Write-Host "Installed: msvcp140.dll $((Get-Item $needed[0]).VersionInfo.FileVersion)"

$took = Measure-Command { Start-Process "$PSScriptRoot\hooks-test.exe" -ArgumentList "/S" -Wait }
if ($took.TotalSeconds -gt 5) { throw "The second run took $($took.TotalSeconds) s: it installed the runtime again" }
Write-Host "Second run left the runtime alone"
