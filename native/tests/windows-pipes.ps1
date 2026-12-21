# Exercise the public launcher, with both output streams captured as in Winc.
# Run with pwsh after packaging the Windows ZIP.
param([string]$Package)

$ErrorActionPreference = 'Stop'
if (!$Package) {
    $version = (Get-Content "$PSScriptRoot/../../plugins/winc-svn-plugin/plugin.json" -Raw | ConvertFrom-Json).version
    $Package = "$PSScriptRoot/../../dist/winc-svn-plugin-$version-windows-x64.zip"
}
$root = [IO.Directory]::CreateTempSubdirectory('winc-svn-pipes-').FullName
try {
    Expand-Archive -LiteralPath $Package -DestinationPath "$root/plugin"
    $exe = "$root\plugin\bin\winc-svn-ui.exe"
    $manifest = Get-Content "$root/plugin/plugin.json" -Raw | ConvertFrom-Json
    $wc = "$root\work copy"
    svnadmin create "$root\repo"
    if ($LASTEXITCODE) { throw 'svnadmin create failed' }
    svn checkout -q ([Uri]"$root\repo").AbsoluteUri $wc
    if ($LASTEXITCODE) { throw 'svn checkout failed' }
    $file = "$wc\sample @1.txt"
    'initial' | Set-Content -LiteralPath $file
    svn add -q -- "$file@"
    if ($LASTEXITCODE) { throw 'svn add failed' }
    svn commit -q -m initial -- $wc
    if ($LASTEXITCODE) { throw 'svn commit failed' }

    $failed = @()
    foreach ($id in 'open-panel','focus-commit','log','log-search','history','info') {
        $entry = $manifest.contributes.commands | Where-Object id -eq $id
        $start = [Diagnostics.ProcessStartInfo]::new($exe)
        $start.WorkingDirectory = $wc
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.Environment['TMP'] = $start.Environment['TEMP'] = $root
        foreach ($arg in $entry.args) {
            $start.ArgumentList.Add($arg.Replace('${file:path}', $file))
        }
        $launcher = [Diagnostics.Process]::Start($start)
        try {
            $launcher.StandardInput.Close()
            $stdout = $launcher.StandardOutput.ReadToEndAsync()
            $stderr = $launcher.StandardError.ReadToEndAsync()
            if (!$launcher.WaitForExit(15000)) { throw "$id launcher did not exit" }
            # Winc starts its 200 ms grace period when the launcher exits.
            $eof = [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout,$stderr), 200)
            Start-Sleep -Milliseconds 350
            $windows = @(Get-Process -Name winc-svn-ui -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq $exe -and $_.MainWindowHandle -ne 0 })
            Write-Host "$id exit=$($launcher.ExitCode) pipesClosedWithin200ms=$eof windows=$($windows.Count)"
            if ($launcher.ExitCode -ne 0 -or !$eof -or $windows.Count -ne 1) { $failed += $id }
        } finally {
            $launcher.Dispose()
            # Only stop processes from this test's private copy of the executable.
            Get-Process -Name winc-svn-ui -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq $exe } | ForEach-Object { $_.Kill(); $_.WaitForExit() }
        }
    }
    if ($failed) { throw "Window lifetime regression: $($failed -join ', ')" }
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
