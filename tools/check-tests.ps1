# Every test and policy check that needs no device. `check-release.ps1` runs it before building, so a
# release cannot skip one; run it before a pull request too.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
    elseif ($IsWindows) { "$env:LOCALAPPDATA\Android\Sdk" }
    else { "$HOME/Android/Sdk" }
$env:ANDROID_NDK_HOME = Join-Path $sdk 'ndk/29.0.14206865'
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME

function Step([string]$Name, [string]$Directory, [string]$File, [string[]]$Arguments) {
    @{ Name = $Name; Directory = (Join-Path $root $Directory); File = $File; Arguments = $Arguments }
}
function Script([string]$Name) { Step $Name '.' 'pwsh' @('-NoProfile', '-File', "tools/$Name.ps1") }
$gradle = Join-Path $root ($IsWindows ? 'gradlew.bat' : 'gradlew')
$python = $IsWindows ? 'python' : 'python3'
$clippy = @('ndk', '-t', 'arm64-v8a', '--platform', '33', 'clippy', '--locked')

# Each lane runs its steps in order; the lanes of one stage run side by side. The Rust tests get a
# stage of their own because some measure wall-clock time and fail on a saturated machine.
$stages = @(
    @(
        @{ Steps = @(
            (Step 'Android unit tests and lint' '.' $gradle @(
                ':ui-common:testDebugUnitTest', ':standalone:testDebugUnitTest',
                ':ui-common:lintDebug', ':standalone:lintDebug', ':root-frontend:lintDebug', '--console=plain'))
        ) },
        @{ Steps = @(
            (Step 'Android clippy (daemon, app_native)' 'rust' 'cargo' ($clippy + @('-p', 'daemon', '-p', 'app_native',
                '--all-targets', '--features', 'daemon/debug-module', '--', '-D', 'warnings'))),
            (Step 'Android clippy (runtime)' 'rust' 'cargo' ($clippy + @('-p', 'runtime', '--', '-D', 'warnings')))
        ) },
        @{ Steps = @(
            (Script 'check-architecture'), (Script 'test-architecture-gate'), (Script 'check-dependency-policy'),
            (Script 'test-notice-dependencies'),
            (Step 'tool tests' '.' $python @('-m', 'unittest', 'discover', '-s', 'tools', '-p', 'test_*.py')),
            (Step 'tsnet helper tests' 'go/tsnet-helper' 'go' @('test', './...'))
        ) }
    ),
    @(
        @{ Steps = @((Step 'Rust tests' 'rust' 'cargo' @('test', '--locked', '--workspace'))) }
    )
)

foreach ($stage in $stages) {
    $results = $stage | ForEach-Object -ThrottleLimit 3 -Parallel {
        foreach ($step in $_.Steps) {
            Set-Location $step.Directory
            $watch = [Diagnostics.Stopwatch]::StartNew()
            $arguments = $step.Arguments
            # A step that cannot even start has not passed.
            try { $output = & $step.File @arguments 2>&1; $code = $LASTEXITCODE }
            catch { $output = $_; $code = -1 }
            [pscustomobject]@{ Name = $step.Name; Code = $code; Output = $output; Seconds = [int]$watch.Elapsed.TotalSeconds }
            if ($code -ne 0) { break }
        }
    }
    foreach ($result in $results) {
        if ($result.Code -eq 0) { Write-Output "PASS $($result.Name) ($($result.Seconds) s)"; continue }
        $result.Output | Select-Object -Last 60 | Out-String | Write-Output
    }
    $failed = @($results | Where-Object Code -ne 0)
    if ($failed) { throw "FAIL $(($failed | ForEach-Object { "$($_.Name) (exit $($_.Code))" }) -join ', ')" }
}
Write-Output 'RESULT PASS check-tests'
