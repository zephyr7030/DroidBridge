$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot -Parent
$checker = Join-Path $PSScriptRoot 'check-architecture.ps1'
$tmpParent = [IO.Path]::GetFullPath((Join-Path $root 'build/tmp'))
$fixture = [IO.Path]::GetFullPath((Join-Path $tmpParent ("architecture-gate-" + [guid]::NewGuid().ToString('N'))))
$script:assertions = 0

function Assert-True([bool]$Condition, [string]$Message) {
    $script:assertions++
    if (-not $Condition) { throw "ARCHITECTURE_GATE_TEST_FAILED: $Message" }
}

function Write-Fixture([string]$RelativePath, [string]$Content) {
    $path = Join-Path $fixture $RelativePath
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path)) | Out-Null
    [IO.File]::WriteAllText($path, $Content, [Text.UTF8Encoding]::new($false))
}

function Invoke-Gate {
    try { & $checker -RepositoryRoot $fixture | Out-Null }
    finally { Set-Location $root }
}

# Rejected for its own reason: a fixture that lacks a file would be rejected as well.
function Assert-Rejected([string]$RelativePath, [string]$Content, [string]$Reason) {
    Write-Fixture $RelativePath $Content
    $refusal = ''
    try { Invoke-Gate } catch { $refusal = "$_" }
    if ($sources.Contains($RelativePath)) { Write-Fixture $RelativePath $sources[$RelativePath] }
    else { Remove-Item -LiteralPath (Join-Path $fixture $RelativePath) -Force }
    Assert-True ($refusal -like "*$Reason*") "$RelativePath should be refused with '$Reason', got '$refusal'"
}

$standalone = 'standalone/src/main/java/com/droidbridge/standalone'
$rootOnly = 'impl CommandProcessPort for Magisk { fn run() { validate_command_process_request(&request, RunAs::Root) } }'
$session = 'private val runtimeSession = AtomicReference(RuntimeSessionState(false, null))'
$sources = @{
    'rust/crates/runtime/src/core.rs' = 'pub struct RuntimeCore;'
    'rust/crates/runtime/src/ports.rs' = 'pub trait ExecutionPort { fn claim_and_start(&self); fn cancel(&self); }'
    'rust/crates/persistence/src/recovery.rs' = 'pub struct GuardRecoveryPlan; pub struct CleanGuardRecord;'
    'rust/crates/persistence/src/guarded_run.rs' = 'fn guard_command() { command.arg("--lifetime-fd"); }'
    'rust/crates/app_native/src/bin/droidbridge_exec_guard.rs' = 'fn main() { parse("--lifetime-fd") }'
    'rust/crates/app_native/src/command.rs' = 'impl CommandProcessPort for Apk {}'
    'rust/crates/daemon/src/command.rs' = $rootOnly
    "$standalone/runtimehost/RuntimeHostController.kt" = $session
    "$standalone/execution/shizuku/ShizukuController.kt" = 'internal class ShizukuController { fun connect() = Unit }'
    "$standalone/ui/Screen.kt" = 'import com.droidbridge.standalone.client.DroidBridgeClient'
    'ui-common/src/main/java/com/droidbridge/ui/Shared.kt' = 'import com.droidbridge.ui.client.RuntimeConnection'
    'root-frontend/src/main/java/com/droidbridge/root/Screen.kt' = 'import com.droidbridge.ui.client.RuntimeConnection'
}
foreach ($crate in @('runtime', 'persistence', 'app_native', 'daemon')) {
    $sources["rust/crates/$crate/Cargo.toml"] = "[package]`nname = `"$crate`"`nversion = `"0.0.0`"`n"
}

[IO.Directory]::CreateDirectory($fixture) | Out-Null
try {
    foreach ($source in $sources.GetEnumerator()) { Write-Fixture $source.Key $source.Value }
    Invoke-Gate
    Assert-True $true 'conforming fixture was rejected'

    Assert-Rejected "$standalone/ui/Screen.kt" 'import com.droidbridge.standalone.runtimehost.NativeRuntime' 'illegal Kotlin dependency'
    Assert-Rejected 'ui-common/src/main/java/com/droidbridge/ui/Shared.kt' 'import com.droidbridge.standalone.client.DroidBridgeClient' 'illegal Kotlin dependency'
    Assert-Rejected 'root-frontend/src/main/java/com/droidbridge/root/Screen.kt' 'import rikka.shizuku.Shizuku' 'illegal Kotlin dependency'
    Assert-Rejected 'rust/crates/runtime/Cargo.toml' "[dependencies]`npersistence.workspace = true`n" 'illegal Rust edge: runtime -> persistence'
    Assert-Rejected 'rust/crates/runtime/src/core.rs' 'match payload { PublicPayload::Visual { call } => {} }' 'routes a tool'
    Assert-Rejected 'rust/crates/runtime/src/ports.rs' 'pub trait ExecutionPort { fn filesystem_preflight(&self); }' 'preflight of one tool'
    Assert-Rejected 'rust/crates/app_native/src/other.rs' 'pub struct GuardRecoveryPlan;' 'guard recovery belongs to'
    Assert-Rejected 'rust/crates/daemon/src/other.rs' 'fn start() { command.arg("--lifetime-fd"); }' 'starting the guard belongs to'
    Assert-Rejected 'rust/crates/runtime/src/other.rs' 'impl CommandProcessPort for Third {}' 'a command surface belongs to'
    Assert-Rejected 'rust/crates/app_native/src/command.rs' 'impl CommandProcessPort for Apk { fn run() { libc::setuid(0) } }' 'the App changes its identity'
    Assert-Rejected 'rust/crates/daemon/src/command.rs' ($rootOnly + ' fn other() { libc::setresuid(2000) }') 'the daemon changes its identity'
    Assert-Rejected 'rust/crates/daemon/src/command.rs' ($rootOnly + ' const VIA: &str = "ShizukuProcessStart";') 'forwards a command'
    Assert-Rejected 'rust/crates/daemon/src/command.rs' ($rootOnly.Replace('Root', 'Shell')) 'another identity than root'
    Assert-Rejected "$standalone/runtimehost/RuntimeHostController.kt" "$session`nprivate val started = AtomicBoolean(false)" 'split across atomics'
    Assert-Rejected "$standalone/execution/shizuku/ShizukuController.kt" 'internal class ShizukuController { private suspend fun executeProcess() = Unit }' 'runs a tool'
} finally {
    $resolved = [IO.Path]::GetFullPath($fixture)
    if ($resolved.StartsWith($tmpParent + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $resolved)) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}

Write-Output "ARCHITECTURE_GATE_ASSERTIONS=$script:assertions"
