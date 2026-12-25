use crate::common::string_enum;
use crate::*;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{borrow::Cow, collections::BTreeMap};
fn d1() -> u32 {
    1
}
fn d10() -> u32 {
    10
}
fn d50() -> u32 {
    50
}
fn d500ms() -> u64 {
    500
}
fn d64() -> u8 {
    64
}
fn d100() -> u32 {
    100
}
fn d200() -> u32 {
    200
}
fn d300() -> u64 {
    300
}
fn d60000() -> u64 {
    60_000
}
fn d443() -> u16 {
    443
}
fn d500() -> u32 {
    500
}
fn d5000() -> u64 {
    5_000
}
fn d10k() -> u64 {
    10_000
}
fn d30s() -> u64 {
    30_000
}
fn d60s() -> u64 {
    60_000
}
fn d64k() -> u64 {
    65_536
}
fn d64m() -> u64 {
    67_108_864
}
fn d30min() -> u64 {
    1_800_000
}
fn d65535() -> u16 {
    65_535
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "tool")]
#[schemars(deny_unknown_fields)]
pub enum PublicPayload {
    #[serde(rename = "context")]
    Context {
        #[serde(flatten)]
        call: ContextCall,
    },
    #[serde(rename = "filesystem")]
    Filesystem {
        #[serde(flatten)]
        call: FilesystemCall,
    },
    #[serde(rename = "command")]
    Command {
        #[serde(flatten)]
        call: CommandCall,
    },
    #[serde(rename = "network")]
    Network {
        #[serde(flatten)]
        call: NetworkCall,
    },
    #[serde(rename = "visual")]
    Visual {
        #[serde(flatten)]
        call: VisualCall,
    },
    #[serde(rename = "android")]
    Android {
        #[serde(flatten)]
        call: AndroidCall,
    },
    #[serde(rename = "automation")]
    Automation {
        #[serde(flatten)]
        call: AutomationCall,
    },
    #[serde(rename = "task_control")]
    TaskControl {
        #[serde(flatten)]
        call: TaskControlCall,
    },
}

impl<'de> Deserialize<'de> for PublicPayload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = serde_json::Value::deserialize(deserializer)?;
        let object = value
            .as_object_mut()
            .ok_or_else(|| de::Error::custom("payload must be an object"))?;
        if object.len() != 3
            || !object.contains_key("tool")
            || !object.contains_key("action")
            || !object.contains_key("input")
        {
            return Err(de::Error::custom(
                "payload must contain exactly tool, action, and input",
            ));
        }
        let tool = object
            .remove("tool")
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .ok_or_else(|| de::Error::custom("tool must be a string"))?;
        let call = serde_json::Value::Object(object.clone());
        macro_rules! decode {
            ($type:ty, $variant:ident) => {
                serde_json::from_value::<$type>(call)
                    .map(|call| Self::$variant { call })
                    .map_err(de::Error::custom)
            };
        }
        match tool.as_str() {
            "context" => decode!(ContextCall, Context),
            "filesystem" => decode!(FilesystemCall, Filesystem),
            "command" => decode!(CommandCall, Command),
            "network" => decode!(NetworkCall, Network),
            "visual" => decode!(VisualCall, Visual),
            "android" => decode!(AndroidCall, Android),
            "automation" => decode!(AutomationCall, Automation),
            "task_control" => decode!(TaskControlCall, TaskControl),
            _ => Err(de::Error::custom("unknown mother tool")),
        }
    }
}

string_enum!(ContextDetail{Compact=>"compact",Full=>"full"});
#[allow(clippy::derivable_impls)]
impl Default for ContextDetail {
    fn default() -> Self {
        Self::Compact
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum ContextCall {
    #[serde(rename = "status")]
    Status(ContextStatusInput),
    #[serde(rename = "catalog")]
    Catalog(ContextCatalogInput),
    #[serde(rename = "diagnostics")]
    Diagnostics(ContextDiagnosticsInput),
}
#[derive(Clone, Debug, Default, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextDiagnosticsInput {}
#[derive(Clone, Debug, Default, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextStatusInput {
    /// compact returns device, runtime and capabilities. full also includes grants, components and compatibility. Use full when checking component versions.
    #[serde(default)]
    pub detail: ContextDetail,
}
#[derive(Clone, Debug, Default, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextCatalogInput {
    /// A tool name, such as `visual`: lists its actions with the fields each takes. Empty lists the tools.
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub detail: ContextDetail,
}
#[derive(Clone, Copy, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceCompact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<Battery>,
    pub sdk_int: u32,
    pub abi: String,
    pub timezone: String,
    /// The name the owner gave the phone in Settings, else its model, as of Runtime start; it
    /// tells apart several phones connected to the same client.
    pub name: String,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceFull {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<Battery>,
    pub sdk_int: u32,
    pub abi: String,
    pub timezone: String,
    /// The name the owner gave the phone in Settings, else its model, as of Runtime start; it
    /// tells apart several phones connected to the same client.
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    pub device: String,
    pub build_fingerprint: String,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStatus {
    pub host: RuntimeHost,
    pub host_generation: u64,
    pub readiness: RuntimeReadiness,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextStatusCompact {
    pub device: DeviceCompact,
    pub runtime: RuntimeStatus,
    pub capabilities: EffectiveCapabilities,
    pub product: ProductStatus,
}
/// DroidBridge itself: the installed version, the newest signed release once one was checked, and
/// where its source and issue tracker are.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductStatus {
    pub version: String,
    /// Absent until the Runtime has verified the signed release manifest; it checks at most every
    /// few hours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_release: Option<LatestRelease>,
    pub source_url: String,
    pub issues_url: String,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatestRelease {
    pub version: String,
    pub published_at: String,
    /// Whether this release is newer than the installed version. Installing it is the owner's
    /// choice, made in the DroidBridge app (or the root manager for the root edition).
    pub newer: bool,
    pub release_url: String,
    pub checked_at: String,
}
/// The fault records the App's diagnostics export contains, newest first.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextDiagnosticsResult {
    pub product_version: String,
    pub faults: Vec<FaultFact>,
    /// Roles whose fault file could not be read or was malformed; their faults are unknown.
    pub unreadable: Vec<FaultRoleName>,
    /// Where a fault is reported: include these records, the product version and the device's
    /// SDK level.
    pub issues_url: String,
    pub source_url: String,
}
string_enum!(FaultRoleName { Runtime=>"runtime", Host=>"host", Supervisor=>"supervisor", Maintenance=>"maintenance" });
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaultFact {
    pub role: FaultRoleName,
    pub at: String,
    pub component: String,
    pub code: String,
    pub phase: String,
    pub product_version: String,
    pub repeat_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextStatusFull {
    pub device: DeviceFull,
    pub runtime: RuntimeStatus,
    pub capabilities: EffectiveCapabilities,
    pub grants: GrantFacts,
    pub components: ComponentStatus,
    pub compatibility: Compatibility,
    pub product: ProductStatus,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionFact {
    pub version_name: String,
    pub version_code: u64,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeComponent {
    pub host: RuntimeHost,
    pub component_version: String,
    pub protocol_version: u32,
    pub store_schema_version: u32,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntegrationFact {
    pub integration_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manager_version: Option<String>,
    pub state: CapabilityState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagiskComponent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon_version: Option<String>,
    pub state: CapabilityState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentStatus {
    pub apk: VersionFact,
    pub runtime_host: RuntimeComponent,
    pub shizuku: IntegrationFact,
    pub magisk: MagiskComponent,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    pub protocol: CompatibilityState,
    pub store_schema: CompatibilityState,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogAction {
    pub name: String,
    pub automation_compatible: bool,
    /// The fields the action's `input` takes, one entry per shape.
    pub input: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability_requirement: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextCatalogResult {
    pub current_namespace: String,
    pub root_tools: Vec<MotherTool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub siblings: Vec<MotherTool>,
    pub actions: Vec<CatalogAction>,
}

string_enum!(FileType{File=>"file",Directory=>"directory",Symlink=>"symlink",Other=>"other"});
string_enum!(DataEncoding{Utf8=>"utf8",Base64=>"base64"});
#[allow(clippy::derivable_impls)]
impl Default for DataEncoding {
    fn default() -> Self {
        Self::Utf8
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum FilesystemCall {
    #[serde(rename = "inspect")]
    Inspect(FilesystemInspectInput),
    #[serde(rename = "read")]
    Read(FilesystemReadInput),
    #[serde(rename = "write")]
    Write(FilesystemWriteInput),
    #[serde(rename = "manage")]
    Manage(FilesystemManageInput),
    #[serde(rename = "download")]
    Download(FilesystemDownloadInput),
    #[serde(rename = "archive")]
    Archive(FilesystemArchiveInput),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemInspectInput {
    pub target: FileTarget,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default = "d1")]
    #[schemars(range(min = 1, max = 16))]
    pub max_depth: u32,
    #[serde(default = "d200")]
    #[schemars(range(min = 1, max = 5000))]
    pub max_entries: u32,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub entry_type: FileType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemInspectResult {
    pub target: FileTarget,
    #[serde(rename = "type")]
    pub target_type: FileType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<FileEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum ReadSource {
    Target {
        target: FileTarget,
    },
    DataRef {
        /// A data_ref, stdout_ref or stderr_ref from a result, read in pages like a file.
        data_ref: String,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemReadInput {
    #[serde(flatten)]
    pub source: ReadSource,
    /// Byte offset in the source. Advance by returned_bytes, not by decoded text length.
    #[serde(default)]
    pub offset: u64,
    /// Maximum source bytes returned in this page. Continue reading while truncated is true. A page too long for one result comes as data_ref; read that in smaller pages.
    #[serde(default = "d64k")]
    #[schemars(range(min = 1, max = 1048576))]
    pub max_bytes: u64,
    /// Encoding of returned data. Use base64 for binary files. A utf8 page ends with a whole character, so it may be a few bytes shorter than max_bytes.
    #[serde(default)]
    pub encoding: DataEncoding,
}

impl<'de> Deserialize<'de> for FilesystemReadInput {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            target: Option<FileTarget>,
            data_ref: Option<String>,
            #[serde(default)]
            offset: u64,
            #[serde(default = "d64k")]
            max_bytes: u64,
            #[serde(default)]
            encoding: DataEncoding,
        }

        let wire = Wire::deserialize(deserializer)?;
        let source = match (wire.target, wire.data_ref) {
            (Some(target), None) => ReadSource::Target { target },
            (None, Some(data_ref)) => ReadSource::DataRef { data_ref },
            _ => {
                return Err(de::Error::custom(
                    "filesystem.read requires exactly one of target or data_ref",
                ));
            }
        };
        Ok(Self {
            source,
            offset: wire.offset,
            max_bytes: wire.max_bytes,
            encoding: wire.encoding,
        })
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemReadResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_ref: Option<String>,
    pub returned_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_size: Option<u64>,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "mode")]
pub enum FilesystemWriteInput {
    #[serde(rename = "create")]
    Create {
        target: FileTarget,
        content: String,
        #[serde(default)]
        encoding: DataEncoding,
    },
    #[serde(rename = "replace")]
    Replace {
        target: FileTarget,
        content: String,
        #[serde(default)]
        encoding: DataEncoding,
    },
    #[serde(rename = "edit")]
    Edit {
        target: FileTarget,
        #[schemars(length(min = 1, max = 100))]
        replacements: Vec<Replacement>,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub old: String,
    pub new: String,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemWriteResult {
    pub bytes_written: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum FilesystemManageInput {
    #[serde(rename = "mkdir")]
    Mkdir {
        target: FileTarget,
        #[serde(default)]
        parents: bool,
    },
    #[serde(rename = "copy")]
    Copy {
        source: FileTarget,
        destination: FileTarget,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        overwrite: bool,
    },
    #[serde(rename = "move")]
    Move {
        source: FileTarget,
        destination: FileTarget,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        overwrite: bool,
    },
    #[serde(rename = "delete")]
    Delete {
        target: FileTarget,
        #[serde(default)]
        recursive: bool,
    },
}
string_enum!(ManageOperation{Mkdir=>"mkdir",Copy=>"copy",Move=>"move",Delete=>"delete"});
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemManageResult {
    pub operation: ManageOperation,
    pub completed: True,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<FileTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<FileTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<FileTarget>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemDownloadInput {
    pub url: String,
    pub destination: FileTarget,
    #[serde(default)]
    pub overwrite: bool,
    /// How long the whole download may take, 30 minutes unless set. It also ends when no data arrives for 30 seconds. A download that ends early keeps nothing; the error tells how much had arrived.
    #[serde(default = "d30min")]
    #[schemars(range(min = 1000, max = 3600000))]
    pub timeout_ms: u64,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAccepted {
    pub task_id: TaskId,
}
string_enum!(ArchiveFormat{Zip=>"zip",Tar=>"tar",TarGz=>"tar_gz"});
string_enum!(ArchiveEntryType{File=>"file",Directory=>"directory",Symlink=>"symlink",Other=>"other"});
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum FilesystemArchiveInput {
    #[serde(rename = "list")]
    List {
        target: FileTarget,
        #[serde(default = "d200")]
        #[schemars(range(min = 1, max = 5000))]
        max_entries: u32,
    },
    #[serde(rename = "extract")]
    Extract {
        target: FileTarget,
        destination: FileTarget,
        #[serde(default)]
        overwrite: bool,
    },
    #[serde(rename = "create")]
    Create {
        #[schemars(length(min = 1, max = 1000))]
        sources: Vec<FileTarget>,
        destination: FileTarget,
        format: ArchiveFormat,
        #[serde(default)]
        overwrite: bool,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveEntry {
    pub path: String,
    #[serde(rename = "type")]
    pub entry_type: ArchiveEntryType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

string_enum!(RunAs{App=>"app",Shell=>"shell",Root=>"root"});
string_enum!(CommandTerminalState{Completed=>"completed",Failed=>"failed"});
string_enum!(CommandFailureCode{ExecutionFailed=>"EXECUTION_FAILED",Timeout=>"TIMEOUT"});
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum CommandCall {
    #[serde(rename = "run")]
    Run(CommandRunInput),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandRunInput {
    /// The shell command, at most 32768 bytes of UTF-8. Every process it starts stays in its
    /// process group (setsid and setpgid fail with EPERM) and is stopped when the command exits,
    /// times out or is cancelled, background (`&`, `nohup`) ones included: nothing it starts
    /// outlives it.
    pub command: String,
    /// Required execution identity. Choose app, shell or root according to the current capabilities; the result reports requested_run_as and actual_run_as.
    pub run_as: RunAs,
    /// An absolute working directory, at most 4096 bytes of UTF-8.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Text written to the command's standard input, at most 65536 bytes of UTF-8.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// The deadline in milliseconds, 30000 unless set: at most 150000 for app and shell and
    /// 3600000 for root. At the deadline the command and every process it started are stopped.
    #[serde(default = "d30s")]
    #[schemars(range(min = 1000, max = 3600000))]
    pub timeout_ms: u64,
    /// Maximum bytes collected for each of stdout and stderr; stdout_truncated and stderr_truncated tell that there was more. More than 65536 bytes come as stdout_ref or stderr_ref, which filesystem read takes as data_ref.
    #[serde(default = "d64k")]
    #[schemars(range(min = 1024, max = 1048576))]
    pub max_output_bytes: u64,
    /// Return a task_id immediately. Poll task_control.get for the terminal state, then inspect result.state and result.exit_code.
    #[serde(default)]
    pub as_task: bool,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandResult {
    pub state: CommandTerminalState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_code: Option<CommandFailureCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub requested_run_as: RunAs,
    pub actual_run_as: RunAs,
    pub execution_class: ExecutionClass,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_ref: Option<String>,
    pub stdout_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_ref: Option<String>,
    pub stderr_truncated: bool,
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum TaskControlCall {
    #[serde(rename = "list")]
    List(TaskListInput),
    #[serde(rename = "get")]
    Get(TaskGetInput),
    #[serde(rename = "cancel")]
    Cancel(TaskGetInput),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskListInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 7))]
    pub states: Option<Vec<TaskState>>,
    #[serde(default = "d100")]
    #[schemars(range(min = 1, max = 500))]
    pub limit: u32,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskGetInput {
    /// Task identifier returned by the initiating operation. Use that same identifier for get and cancel.
    pub task_id: TaskId,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSummary {
    pub task_id: TaskId,
    pub state: TaskState,
    pub tool: MotherTool,
    pub action: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskListResult {
    pub tasks: Vec<TaskSummary>,
}
/// What a running Task has done so far.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskProgress {
    /// Bytes a download has received.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    /// Absent when the server does not tell the size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// The newest output of a command, at most 2000 bytes of both streams.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSnapshot {
    pub task_id: TaskId,
    pub state: TaskState,
    pub tool: MotherTool,
    pub action: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub cancel_requested: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_class: Option<ExecutionClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<TaskProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskTerminalResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PublicError>,
}

string_enum!(NetworkScope{Interfaces=>"interfaces",Routes=>"routes",Dns=>"dns",Sockets=>"sockets",All=>"all"});
string_enum!(DnsRecordType{A=>"A",Aaaa=>"AAAA"});
#[allow(clippy::derivable_impls)]
impl Default for DnsRecordType {
    fn default() -> Self {
        Self::A
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum NetworkCall {
    #[serde(rename = "inspect")]
    Inspect(NetworkInspectInput),
    #[serde(rename = "capture")]
    Capture(NetworkCaptureInput),
    #[serde(rename = "packet")]
    Packet(NetworkPacketInput),
    #[serde(rename = "diagnose")]
    Diagnose(NetworkDiagnoseInput),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkInspectInput {
    pub scope: NetworkScope,
    #[serde(default = "d200")]
    #[schemars(range(min = 1, max = 5000))]
    pub max_entries: u32,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum CaptureReadSource {
    CaptureRef { capture_ref: String },
    File { file: FileTarget },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum NetworkCaptureInput {
    #[serde(rename = "start")]
    Start {
        interface: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        #[serde(default = "d10k")]
        #[schemars(range(min = 1, max = 1000000))]
        max_packets: u64,
        #[serde(default = "d64m")]
        #[schemars(range(min = 1, max = 268435456))]
        max_bytes: u64,
        #[serde(default = "d60s")]
        #[schemars(range(min = 1, max = 3600000))]
        max_duration_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        persist_to: Option<FileTarget>,
    },
    #[serde(rename = "stop")]
    Stop { capture_id: CaptureId },
    #[serde(rename = "read")]
    Read {
        #[serde(flatten)]
        source: CaptureReadSource,
        #[serde(default)]
        offset_packet: u64,
        #[serde(default = "d200")]
        #[schemars(range(min = 1, max = 5000))]
        max_packets: u32,
        #[serde(default)]
        include_payload: bool,
    },
}

impl<'de> Deserialize<'de> for NetworkCaptureInput {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields, tag = "operation")]
        enum Wire {
            #[serde(rename = "start")]
            Start {
                interface: String,
                filter: Option<String>,
                #[serde(default = "d10k")]
                max_packets: u64,
                #[serde(default = "d64m")]
                max_bytes: u64,
                #[serde(default = "d60s")]
                max_duration_ms: u64,
                persist_to: Option<FileTarget>,
            },
            #[serde(rename = "stop")]
            Stop { capture_id: CaptureId },
            #[serde(rename = "read")]
            Read {
                capture_ref: Option<String>,
                file: Option<FileTarget>,
                #[serde(default)]
                offset_packet: u64,
                #[serde(default = "d200")]
                max_packets: u32,
                #[serde(default)]
                include_payload: bool,
            },
        }

        Ok(match Wire::deserialize(deserializer)? {
            Wire::Start {
                interface,
                filter,
                max_packets,
                max_bytes,
                max_duration_ms,
                persist_to,
            } => Self::Start {
                interface,
                filter,
                max_packets,
                max_bytes,
                max_duration_ms,
                persist_to,
            },
            Wire::Stop { capture_id } => Self::Stop { capture_id },
            Wire::Read {
                capture_ref,
                file,
                offset_packet,
                max_packets,
                include_payload,
            } => {
                let source = match (capture_ref, file) {
                    (Some(capture_ref), None) => CaptureReadSource::CaptureRef { capture_ref },
                    (None, Some(file)) => CaptureReadSource::File { file },
                    _ => {
                        return Err(de::Error::custom(
                            "network.capture read requires exactly one of capture_ref or file",
                        ));
                    }
                };
                Self::Read {
                    source,
                    offset_packet,
                    max_packets,
                    include_payload,
                }
            }
        })
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum PacketDecodeSource {
    Raw { raw_base64: String },
    PacketRef { packet_ref: String },
    Capture { capture_ref: String, index: u64 },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum PacketSource {
    Raw { raw_base64: String },
    Ref { packet_ref: String },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EthernetBuild {
    pub src_mac: String,
    pub dst_mac: String,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type")]
pub enum NetworkBuild {
    #[serde(rename = "ipv4")]
    Ipv4 {
        src: String,
        dst: String,
        #[serde(default = "d64")]
        ttl: u8,
        #[serde(default)]
        identification: u16,
        #[serde(default)]
        dont_fragment: bool,
    },
    #[serde(rename = "ipv6")]
    Ipv6 {
        src: String,
        dst: String,
        #[serde(default = "d64")]
        hop_limit: u8,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type")]
pub enum TransportBuild {
    #[serde(rename = "tcp")]
    Tcp {
        src_port: u16,
        dst_port: u16,
        #[serde(default)]
        sequence: u32,
        #[serde(default)]
        acknowledgement: u32,
        #[serde(default)]
        #[schemars(length(max = 8))]
        flags: Vec<String>,
        #[serde(default = "d65535")]
        window: u16,
    },
    #[serde(rename = "udp")]
    Udp { src_port: u16, dst_port: u16 },
    #[serde(rename = "icmp")]
    Icmp { icmp_type: u8, code: u8 },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum NetworkPacketInput {
    #[serde(rename = "decode")]
    Decode {
        #[serde(flatten)]
        source: PacketDecodeSource,
    },
    #[serde(rename = "build")]
    Build {
        #[serde(skip_serializing_if = "Option::is_none")]
        ethernet: Option<EthernetBuild>,
        network: NetworkBuild,
        transport: TransportBuild,
        #[serde(skip_serializing_if = "Option::is_none")]
        payload_base64: Option<String>,
    },
    #[serde(rename = "inject")]
    Inject {
        interface: String,
        packet: PacketSource,
        #[serde(default = "d1")]
        #[schemars(range(min = 1, max = 100))]
        count: u32,
        #[serde(default)]
        #[schemars(range(max = 60000))]
        interval_ms: u64,
    },
}

/// Serde refuses every field of a flattened source under `deny_unknown_fields`, so the decode
/// source is read from explicit wire fields and must name exactly one R-NET-006 source.
impl<'de> Deserialize<'de> for NetworkPacketInput {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields, tag = "operation")]
        enum Wire {
            #[serde(rename = "decode")]
            Decode {
                raw_base64: Option<String>,
                packet_ref: Option<String>,
                capture_ref: Option<String>,
                index: Option<u64>,
            },
            #[serde(rename = "build")]
            Build {
                ethernet: Option<EthernetBuild>,
                network: NetworkBuild,
                transport: TransportBuild,
                payload_base64: Option<String>,
            },
            #[serde(rename = "inject")]
            Inject {
                interface: String,
                packet: PacketSource,
                #[serde(default = "d1")]
                count: u32,
                #[serde(default)]
                interval_ms: u64,
            },
        }

        Ok(match Wire::deserialize(deserializer)? {
            Wire::Decode {
                raw_base64,
                packet_ref,
                capture_ref,
                index,
            } => {
                let source = match (raw_base64, packet_ref, capture_ref, index) {
                    (Some(raw_base64), None, None, None) => PacketDecodeSource::Raw { raw_base64 },
                    (None, Some(packet_ref), None, None) => {
                        PacketDecodeSource::PacketRef { packet_ref }
                    }
                    (None, None, Some(capture_ref), Some(index)) => {
                        PacketDecodeSource::Capture { capture_ref, index }
                    }
                    _ => {
                        return Err(de::Error::custom(
                            "network.packet decode requires exactly one of raw_base64, packet_ref or capture_ref with index",
                        ));
                    }
                };
                Self::Decode { source }
            }
            Wire::Build {
                ethernet,
                network,
                transport,
                payload_base64,
            } => Self::Build {
                ethernet,
                network,
                transport,
                payload_base64,
            },
            Wire::Inject {
                interface,
                packet,
                count,
                interval_ms,
            } => Self::Inject {
                interface,
                packet,
                count,
                interval_ms,
            },
        })
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "test")]
pub enum NetworkDiagnoseInput {
    #[serde(rename = "connectivity")]
    Connectivity {},
    #[serde(rename = "dns")]
    Dns {
        name: String,
        #[serde(default)]
        record_type: DnsRecordType,
    },
    #[serde(rename = "tcp")]
    Tcp {
        host: String,
        #[schemars(range(min = 1))]
        port: u16,
        #[serde(default = "d5000")]
        #[schemars(range(min = 100, max = 60000))]
        timeout_ms: u64,
    },
    #[serde(rename = "tls")]
    Tls {
        host: String,
        #[serde(default = "d443")]
        #[schemars(range(min = 1))]
        port: u16,
        #[serde(skip_serializing_if = "Option::is_none")]
        server_name: Option<String>,
        #[serde(default = "d5000")]
        #[schemars(range(min = 100, max = 60000))]
        timeout_ms: u64,
    },
    #[serde(rename = "route")]
    Route { destination_ip: String },
}

string_enum!(ImageFormat{Heic=>"heic",Jpeg=>"jpeg",Png=>"png"});
string_enum!(InteractionTarget{Node=>"node",Coordinate=>"coordinate",Focused=>"focused"});
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum VisualCall {
    #[serde(rename = "observe")]
    Observe(VisualObserveInput),
    #[serde(rename = "view")]
    View(VisualViewInput),
    #[serde(rename = "interact")]
    Interact(VisualInteractInput),
    #[serde(rename = "sequence")]
    Sequence(VisualSequenceInput),
    #[serde(rename = "read_list")]
    ReadList(VisualReadListInput),
    #[serde(rename = "lease")]
    Lease(VisualLeaseInput),
    #[serde(rename = "second_screen")]
    SecondScreen(VisualSecondScreenInput),
}
string_enum!(VisualScreen{Main=>"main",Second=>"second"});
string_enum!(HandOverThen{Resume=>"resume",Close=>"close",Keep=>"keep"});
string_enum!(HandOverState{WithUser=>"with_user",Returned=>"returned",Closed=>"closed",Kept=>"kept"});
string_enum!(HandOverLease{Paused=>"paused",Resumed=>"resumed",Ended=>"ended",NotHeld=>"not_held"});
/// The second screen runs an app where the user does not see it on the phone's own screen, so you can work while they keep using the phone. They watch it in a small floating window and can stop it at any time.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum VisualSecondScreenInput {
    /// Open an app on the second screen, creating the screen when needed, and return what it shows in `observation`. Apps you opened before stay there: open one again to go back to its page, without closing in between. An app the user has open in the background comes with their page (`borrowed` in the result) and goes back when you close; one they have in front is refused.
    #[serde(rename = "open")]
    Open {
        /// The app's name as the phone shows it under its icon, or its exact package name. Package names differ between phones, so do not guess one.
        package_name: String,
        /// Only for an app you handed over: it comes back by itself when the user presses Done; set this true to take it back if they only tell you they are done.
        #[serde(default)]
        borrow: bool,
    },
    #[serde(rename = "status")]
    Status {},
    /// Move the app to the main screen, in front of the user, with its page unchanged. `handoff` in the result says how far it got.
    #[serde(rename = "hand_over")]
    HandOver {
        /// What becomes of the app. `resume`: the user does something midway and you go on afterwards; a small window shows your message with a Done button, the call waits up to 45 seconds, and Done brings the app back here. `close`: the user does the last step and Done closes the app; the call does not wait. `keep`: you are finished and the app stays open for the user, with no window and no Done.
        then: HandOverThen,
        /// For `resume` and `close`: what the user must do, as one short request in their language, such as "Please enter your password" or "请输入密码". Do not mention a button: the window adds "then tap Done" itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1, max = 120))]
        message: Option<String>,
    },
    /// Go on waiting, up to 45 seconds, for the user to press Done after a `hand_over`; returns as soon as they do. Waiting ends after about three minutes in all; then end your turn.
    #[serde(rename = "wait")]
    Wait {},
    /// End the second screen. Apps opened there are closed with it and borrowed ones go back to the main screen. Use it as soon as the task is done and nobody needs the app.
    #[serde(rename = "close")]
    Close {},
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualSecondScreenResult {
    pub open: bool,
    /// The app in front on the second screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borrowed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayGeometry>,
    /// Where a `hand_over` stands. `with_user`: the user has the app and has not pressed Done. `returned`: they pressed Done and the app is back here. `closed`: they pressed Done and the app was closed. `kept`: the app is theirs for good.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandOverState>,
    /// Whether the user has seen the small window with your message. False while the app in front hides floating windows, and for `keep`, which shows none; absent when the phone cannot tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_shown: Option<bool>,
    /// What became of a lease on screen input. `paused`: nothing to release, it does not hold back the user. `resumed`: the same lease_id is valid again. `ended`: go on without lease_id. `not_held`: there was none, and you need none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_lease: Option<HandOverLease>,
    /// The app the user has in front of them after `hand_over`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_screen_app: Option<String>,
    /// What to do next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// After `open`: what the app shows, with references to act on. It brings no screenshot; observe with `include_image` when the controls do not tell enough.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<VisualObserveResult>,
    /// Why `observation` is missing. The app is open; observe it instead of opening it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_unavailable_reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum VisualLeaseInput {
    /// Take exclusive use of screen input, for when several agents share the phone; one agent alone needs no lease. While the lease is held, every interaction must carry its `lease_id`; observing is never restricted.
    #[serde(rename = "acquire")]
    Acquire {
        /// How long the lease survives without an interaction that uses it; each such interaction renews it.
        #[serde(default = "d60000")]
        #[schemars(range(min = 1000, max = 600000))]
        ttl_ms: u64,
    },
    #[serde(rename = "release")]
    Release { lease_id: UuidV4 },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualLeaseResult {
    pub lease_id: UuidV4,
    /// Time left before the lease lapses; 0 once it is released.
    pub expires_in_ms: u64,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualObserveInput {
    /// Request a screenshot. In MCP, an available screenshot is returned as an image content block.
    #[serde(default = "yes")]
    pub include_image: bool,
    /// Request UI nodes for node_ref-based interactions. Set false for screenshot-only control.
    #[serde(default = "yes")]
    pub include_nodes: bool,
    /// Maximum number of returned UI nodes when include_nodes is true.
    #[serde(default = "d500")]
    #[schemars(range(min = 1, max = 5000))]
    pub max_nodes: u32,
    /// Also return layout containers that show nothing and take no input. They are left out by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_layout: bool,
    /// Leave it out to work on the second screen, or on the main screen of a phone without one. `main` is the phone's own screen, where the user is: set it only when the task is about what they are looking at. Interactions go to the screen their observation came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<VisualScreen>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum VisualSource {
    Path { path: String },
    ContentUri { content_uri: String },
    ImageRef { image_ref: String },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisualViewInput {
    #[serde(flatten)]
    pub source: VisualSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
}

impl<'de> Deserialize<'de> for VisualViewInput {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            path: Option<String>,
            content_uri: Option<String>,
            image_ref: Option<String>,
            region: Option<Region>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let source = match (wire.path, wire.content_uri, wire.image_ref) {
            (Some(path), None, None) => VisualSource::Path { path },
            (None, Some(content_uri), None) => VisualSource::ContentUri { content_uri },
            (None, None, Some(image_ref)) => VisualSource::ImageRef { image_ref },
            _ => {
                return Err(de::Error::custom(
                    "visual.view requires exactly one of path, content_uri, or image_ref",
                ));
            }
        };
        Ok(Self {
            source,
            region: wire.region,
        })
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "target")]
pub enum PointTarget {
    #[serde(rename = "node")]
    Node {
        /// Node reference returned by an observation that requested UI nodes.
        node_ref: String,
    },
    #[serde(rename = "coordinate")]
    Coordinate {
        /// Identifier from the observation used to choose these coordinates. Use a fresh observation if the reference is stale.
        observation_id: UuidV4,
        /// Horizontal coordinate in native display pixels: 0 <= x < display.width.
        x: u32,
        /// Vertical coordinate in native display pixels: 0 <= y < display.height.
        y: u32,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "operation")]
#[schemars(deny_unknown_fields, transform = flatten_target_alternatives, transform = offer_key_names)]
pub enum VisualInteractInput {
    #[serde(rename = "tap")]
    Tap {
        #[serde(flatten)]
        target: PointTarget,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "long_press")]
    LongPress {
        #[serde(flatten)]
        target: PointTarget,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "multi_tap")]
    MultiTap {
        #[serde(flatten)]
        target: PointTarget,
        /// How many taps follow each other quickly: 2 is a double tap.
        #[schemars(range(min = 2, max = 20))]
        count: u32,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "swipe")]
    Swipe {
        /// Identifier from the observation used to choose the coordinates.
        observation_id: UuidV4,
        /// Horizontal coordinate in native display pixels.
        from_x: u32,
        /// Vertical coordinate in native display pixels.
        from_y: u32,
        /// Horizontal coordinate in native display pixels.
        to_x: u32,
        /// Vertical coordinate in native display pixels.
        to_y: u32,
        /// How long the finger moves. A drag first holds still until the item is picked up, which is not counted.
        #[serde(default = "d300")]
        #[schemars(range(min = 1, max = 10000))]
        duration_ms: u64,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "drag")]
    Drag {
        /// Identifier from the observation used to choose the coordinates.
        observation_id: UuidV4,
        /// Horizontal coordinate in native display pixels.
        from_x: u32,
        /// Vertical coordinate in native display pixels.
        from_y: u32,
        /// Horizontal coordinate in native display pixels.
        to_x: u32,
        /// Vertical coordinate in native display pixels.
        to_y: u32,
        /// How long the finger moves. A drag first holds still until the item is picked up, which is not counted.
        #[serde(default = "d300")]
        #[schemars(range(min = 1, max = 10000))]
        duration_ms: u64,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "pinch")]
    Pinch {
        /// Identifier from the observation used to choose the coordinates.
        observation_id: UuidV4,
        /// Horizontal centre between the two fingers, such as the middle of the map or picture; not near an edge of the screen.
        x: u32,
        /// Vertical centre between the two fingers.
        y: u32,
        /// Above 1 spreads two fingers to zoom in, below 1 brings them together to zoom out. The app decides how far it follows, so look at the result and repeat if needed.
        #[schemars(range(min = 0.2, max = 5.0))]
        scale: f64,
        /// How long the fingers move.
        #[serde(default = "d500ms")]
        #[schemars(range(min = 100, max = 10000))]
        duration_ms: u64,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "rotate")]
    Rotate {
        /// Identifier from the observation used to choose the coordinates.
        observation_id: UuidV4,
        /// Horizontal centre between the two fingers, such as the middle of the map or picture; not near an edge of the screen.
        x: u32,
        /// Vertical centre between the two fingers.
        y: u32,
        /// How far two fingers turn around the centre: positive is clockwise.
        #[schemars(range(min = -360, max = 360))]
        degrees: i32,
        /// How long the fingers move.
        #[serde(default = "d500ms")]
        #[schemars(range(min = 100, max = 10000))]
        duration_ms: u64,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "text")]
    Text {
        /// Text to enter. On the second screen it replaces what the editor holds. On the main screen, the App edition without its accessibility service types only English letters, digits and symbols.
        text: String,
        /// Optional editable node reference. Omit it to enter text into the focused editor; tap the editor first.
        #[serde(skip_serializing_if = "Option::is_none")]
        node_ref: Option<String>,
        /// Observation the focused editor was chosen from. MCP requires it when `node_ref` is omitted; input is refused when the foreground app is no longer the observed one.
        #[serde(skip_serializing_if = "Option::is_none")]
        observation_id: Option<UuidV4>,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
    #[serde(rename = "key")]
    Key {
        /// Android key code, for a key that `key` does not name, such as 224 Wake Up.
        key_code: i32,
        #[serde(default)]
        meta_state: i32,
        /// Observation the key is meant for. MCP requires it except for Wake Up (224); input is refused when the foreground app is no longer the observed one.
        #[serde(skip_serializing_if = "Option::is_none")]
        observation_id: Option<UuidV4>,
        /// Lease taken with `visual.lease`; required while a lease is held.
        #[serde(skip_serializing_if = "Option::is_none")]
        lease_id: Option<UuidV4>,
        /// Return the screen's controls as they are after this input, in `observation`, so no separate observe is needed. It brings no screenshot.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        observe: bool,
    },
}

/// Connector importers both hoist nested unions and ignore `const`, so alternatives that differ
/// only in a constant all match one call and it is refused as matching several schemas. Each
/// target therefore becomes one self-contained alternative whose `operation` enumerates every
/// operation sharing that exact shape, leaving the alternatives distinct by their fields alone.
/// Any shape this does not recognise panics at generation.
fn flatten_target_alternatives(schema: &mut schemars::Schema) {
    use serde_json::{Map, Value, json};

    fn object<'a>(value: &'a Value, allowed: &[&str], what: &str) -> &'a Map<String, Value> {
        let map = value
            .as_object()
            .unwrap_or_else(|| panic!("{what} is not an object schema"));
        if let Some(key) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
            panic!("{what} has unexpected schema keyword {key}");
        }
        assert_eq!(
            map.get("type"),
            Some(&json!("object")),
            "{what} is not typed as an object"
        );
        map
    }
    fn names(map: &Map<String, Value>, what: &str) -> Vec<Value> {
        map.get("required")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("{what} has no required list"))
            .clone()
    }

    let alternatives = schema
        .get_mut("oneOf")
        .and_then(Value::as_array_mut)
        .expect("visual interaction schema is a oneOf");
    let mut flat: Vec<Value> = Vec::with_capacity(alternatives.len());
    let mut add = |candidate: Value, operation: Value| {
        let shape = |alternative: &Value| {
            let mut shape = alternative.clone();
            shape["properties"]
                .as_object_mut()
                .expect("alternative properties")
                .remove("operation");
            shape
        };
        match flat
            .iter_mut()
            .find(|known| shape(known) == shape(&candidate))
        {
            Some(known) => known["properties"]["operation"]["enum"]
                .as_array_mut()
                .expect("operation enum")
                .push(operation),
            None => flat.push(candidate),
        }
    };
    let only = |operation: &Value| json!({"type": "string", "enum": [operation]});
    for alternative in alternatives.drain(..) {
        if alternative.get("oneOf").is_none() {
            let mut alternative = alternative;
            let operation = alternative["properties"]["operation"]["const"].clone();
            assert!(operation.is_string(), "operation has no constant");
            alternative["properties"]["operation"] = only(&operation);
            add(alternative, operation);
            continue;
        }
        let parent = object(
            &alternative,
            &[
                "type",
                "properties",
                "oneOf",
                "required",
                "unevaluatedProperties",
            ],
            "operation with nested targets",
        );
        assert_eq!(parent.get("unevaluatedProperties"), Some(&json!(false)));
        let parent_properties = parent["properties"].as_object().expect("parent properties");
        let operation = parent_properties
            .get("operation")
            .and_then(|operation| operation.get("const"))
            .cloned()
            .expect("operation constant");
        for target in parent["oneOf"].as_array().expect("nested target union") {
            let child = object(target, &["type", "properties", "required"], "point target");
            assert!(
                child["properties"]["target"]["const"].is_string(),
                "point target has no target constant"
            );
            let mut properties = parent_properties.clone();
            for (name, property) in child["properties"].as_object().expect("target properties") {
                assert!(
                    properties.insert(name.clone(), property.clone()).is_none(),
                    "target property {name} overlaps its operation's own property"
                );
            }
            properties.insert("operation".to_owned(), only(&operation));
            let mut required = names(parent, "operation");
            required.extend(names(child, "point target"));
            let candidate = json!({
                "type": "object",
                "properties": properties,
                "additionalProperties": false,
                "required": required,
            });
            add(candidate, operation.clone());
        }
    }
    *alternatives = flat;
}

string_enum!(VisualKey{Back=>"back",Home=>"home",Recents=>"recents",Enter=>"enter",Tab=>"tab",Space=>"space",Backspace=>"backspace",Escape=>"escape",Up=>"up",Down=>"down",Left=>"left",Right=>"right",Center=>"center",PageUp=>"page_up",PageDown=>"page_down",VolumeUp=>"volume_up",VolumeDown=>"volume_down"});
const KEY_NAME_DOC: &str = "The key by its name. back, home, recents and the D-pad keys up, down, left, right and center need no Shizuku; the others need Shizuku or the root edition.";

impl VisualKey {
    const fn code(self) -> i32 {
        match self {
            Self::Back => 4,
            Self::Home => 3,
            Self::Recents => 187,
            Self::Enter => 66,
            Self::Tab => 61,
            Self::Space => 62,
            Self::Backspace => 67,
            Self::Escape => 111,
            Self::Up => 19,
            Self::Down => 20,
            Self::Left => 21,
            Self::Right => 22,
            Self::Center => 23,
            Self::PageUp => 92,
            Self::PageDown => 93,
            Self::VolumeUp => 24,
            Self::VolumeDown => 25,
        }
    }
}

/// `key` is another way to write `key_code`, which is what every stored and executed input carries.
fn offer_key_names(schema: &mut schemars::Schema) {
    let key = schemars::SchemaGenerator::default().root_schema_for::<VisualKey>();
    let alternatives = schema
        .get_mut("oneOf")
        .and_then(serde_json::Value::as_array_mut)
        .expect("visual interaction schema is a oneOf");
    let alternative = alternatives
        .iter_mut()
        .find(|alternative| alternative["properties"]["key_code"].is_object())
        .expect("a key alternative");
    alternative["properties"]["key"] = serde_json::json!({
        "description": KEY_NAME_DOC,
        "type": "string",
        "enum": key.get("enum").expect("key names"),
    });
    alternative["required"]
        .as_array_mut()
        .expect("key fields")
        .retain(|name| name != "key_code");
}

/// Connector importers drop a property declared as `anyOf: [schema, null]` and then refuse the
/// property as unknown. An optional property is omitted rather than sent as null, so every
/// non-required property is published without its null alternative; null is still decoded as absent.
pub(crate) fn publish_optional_without_null(value: &mut serde_json::Value) {
    use serde_json::Value;

    match value {
        Value::Object(map) => {
            let required = map
                .get("required")
                .and_then(Value::as_array)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_else(Vec::<String>::new);
            if let Some(Value::Object(properties)) = map.get_mut("properties") {
                for (name, property) in properties.iter_mut() {
                    if !required.contains(name) {
                        drop_null_alternative(property);
                    }
                }
            }
            for child in map.values_mut() {
                publish_optional_without_null(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(publish_optional_without_null),
        _ => {}
    }
}

fn drop_null_alternative(property: &mut serde_json::Value) {
    use serde_json::{Value, json};

    let null = json!({"type": "null"});
    let Value::Object(map) = property else {
        return;
    };
    if map.get("default") == Some(&Value::Null) {
        map.remove("default");
    }
    if let Some(Value::Array(alternatives)) = map.get("anyOf")
        && alternatives.len() == 2
        && alternatives.contains(&null)
    {
        let kept = alternatives
            .iter()
            .find(|alternative| **alternative != null)
            .cloned()
            .expect("a non-null alternative");
        map.remove("anyOf");
        let Value::Object(kept) = kept else {
            panic!("optional property alternative is not a schema object");
        };
        for (key, schema) in kept {
            assert!(
                map.insert(key.clone(), schema).is_none(),
                "optional property keyword {key} repeats beside its anyOf"
            );
        }
        return;
    }
    if let Some(Value::Array(types)) = map.get_mut("type")
        && types.contains(&json!("null"))
    {
        types.retain(|kind| kind != "null");
        assert_eq!(
            types.len(),
            1,
            "optional property has several non-null types"
        );
        let only = types.remove(0);
        map.insert("type".to_owned(), only);
        if let Some(Value::Array(values)) = map.get_mut("enum") {
            values.retain(|value| !value.is_null());
        }
    }
}

impl VisualInteractInput {
    /// The lease the caller presented with this interaction.
    pub fn lease_id(&self) -> Option<&UuidV4> {
        match self {
            Self::Tap { lease_id, .. }
            | Self::LongPress { lease_id, .. }
            | Self::MultiTap { lease_id, .. }
            | Self::Swipe { lease_id, .. }
            | Self::Drag { lease_id, .. }
            | Self::Pinch { lease_id, .. }
            | Self::Rotate { lease_id, .. }
            | Self::Text { lease_id, .. }
            | Self::Key { lease_id, .. } => lease_id.as_ref(),
        }
    }

    /// Whether the caller wants the screen back with the result.
    pub fn observe(&self) -> bool {
        match self {
            Self::Tap { observe, .. }
            | Self::LongPress { observe, .. }
            | Self::MultiTap { observe, .. }
            | Self::Swipe { observe, .. }
            | Self::Drag { observe, .. }
            | Self::Pinch { observe, .. }
            | Self::Rotate { observe, .. }
            | Self::Text { observe, .. }
            | Self::Key { observe, .. } => *observe,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "operation")]
enum VisualInteractWire {
    #[serde(rename = "tap")]
    Tap {
        #[serde(flatten)]
        target: PointTarget,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "long_press")]
    LongPress {
        #[serde(flatten)]
        target: PointTarget,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "multi_tap")]
    MultiTap {
        #[serde(flatten)]
        target: PointTarget,
        count: u32,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "swipe")]
    Swipe {
        observation_id: UuidV4,
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        #[serde(default = "d300")]
        duration_ms: u64,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "drag")]
    Drag {
        observation_id: UuidV4,
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        #[serde(default = "d300")]
        duration_ms: u64,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "pinch")]
    Pinch {
        observation_id: UuidV4,
        x: u32,
        y: u32,
        scale: f64,
        #[serde(default = "d500ms")]
        duration_ms: u64,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "rotate")]
    Rotate {
        observation_id: UuidV4,
        x: u32,
        y: u32,
        degrees: i32,
        #[serde(default = "d500ms")]
        duration_ms: u64,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "text")]
    Text {
        text: String,
        node_ref: Option<String>,
        observation_id: Option<UuidV4>,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
    #[serde(rename = "key")]
    Key {
        key_code: i32,
        #[serde(default)]
        meta_state: i32,
        observation_id: Option<UuidV4>,
        lease_id: Option<UuidV4>,
        #[serde(default)]
        observe: bool,
    },
}

impl From<VisualInteractWire> for VisualInteractInput {
    fn from(value: VisualInteractWire) -> Self {
        match value {
            VisualInteractWire::Tap {
                target,
                lease_id,
                observe,
            } => Self::Tap {
                target,
                lease_id,
                observe,
            },
            VisualInteractWire::LongPress {
                target,
                lease_id,
                observe,
            } => Self::LongPress {
                target,
                lease_id,
                observe,
            },
            VisualInteractWire::MultiTap {
                target,
                count,
                lease_id,
                observe,
            } => Self::MultiTap {
                target,
                count,
                lease_id,
                observe,
            },
            VisualInteractWire::Swipe {
                observation_id,
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                lease_id,
                observe,
            } => Self::Swipe {
                observation_id,
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                lease_id,
                observe,
            },
            VisualInteractWire::Drag {
                observation_id,
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                lease_id,
                observe,
            } => Self::Drag {
                observation_id,
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                lease_id,
                observe,
            },
            VisualInteractWire::Pinch {
                observation_id,
                x,
                y,
                scale,
                duration_ms,
                lease_id,
                observe,
            } => Self::Pinch {
                observation_id,
                x,
                y,
                scale,
                duration_ms,
                lease_id,
                observe,
            },
            VisualInteractWire::Rotate {
                observation_id,
                x,
                y,
                degrees,
                duration_ms,
                lease_id,
                observe,
            } => Self::Rotate {
                observation_id,
                x,
                y,
                degrees,
                duration_ms,
                lease_id,
                observe,
            },
            VisualInteractWire::Text {
                text,
                node_ref,
                observation_id,
                lease_id,
                observe,
            } => Self::Text {
                text,
                node_ref,
                observation_id,
                lease_id,
                observe,
            },
            VisualInteractWire::Key {
                key_code,
                meta_state,
                observation_id,
                lease_id,
                observe,
            } => Self::Key {
                key_code,
                meta_state,
                observation_id,
                lease_id,
                observe,
            },
        }
    }
}

impl<'de> Deserialize<'de> for VisualInteractInput {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = serde_json::Value::deserialize(deserializer)?;
        // What a tap is given to aim with says which kind of target it is.
        if matches!(
            value.get("operation").and_then(serde_json::Value::as_str),
            Some("tap" | "long_press" | "multi_tap")
        ) && let Some(object) = value.as_object_mut()
            && !object.contains_key("target")
        {
            let target = if object.contains_key("node_ref") {
                "node"
            } else if object.contains_key("observation_id") {
                "coordinate"
            } else {
                return Err(de::Error::custom(
                    "give node_ref, or observation_id with x and y",
                ));
            };
            object.insert("target".to_owned(), target.into());
        }
        if value.get("operation").and_then(serde_json::Value::as_str) == Some("key")
            && let Some(object) = value.as_object_mut()
        {
            match (object.remove("key"), object.contains_key("key_code")) {
                (None, true) => {}
                (None, false) => return Err(de::Error::custom("give key or key_code")),
                (Some(_), true) => {
                    return Err(de::Error::custom("give key or key_code, not both"));
                }
                (Some(name), false) => {
                    let key: VisualKey = serde_json::from_value(name).map_err(de::Error::custom)?;
                    object.insert("key_code".to_owned(), key.code().into());
                }
            }
        }
        // A node reference carries its observation, so naming that one again says nothing else.
        if value.get("target").and_then(serde_json::Value::as_str) == Some("node")
            && let (Some(node), Some(observation)) = (
                value.get("node_ref").and_then(serde_json::Value::as_str),
                value
                    .get("observation_id")
                    .and_then(serde_json::Value::as_str),
            )
            && node
                .split_once(':')
                .is_some_and(|(owner, _)| observation.starts_with(owner))
            && let Some(object) = value.as_object_mut()
        {
            object.remove("observation_id");
        }
        // These are always aimed at coordinates, so saying it as a tap does says nothing else.
        if matches!(
            value.get("operation").and_then(serde_json::Value::as_str),
            Some("swipe" | "drag" | "pinch" | "rotate")
        ) && value.get("target").and_then(serde_json::Value::as_str) == Some("coordinate")
            && let Some(object) = value.as_object_mut()
        {
            object.remove("target");
        }
        let object = value
            .as_object()
            .ok_or_else(|| de::Error::custom("visual interaction input must be an object"))?;
        let operation = object
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| de::Error::custom("visual interaction operation must be a string"))?;
        let allowed: &[&str] = match operation {
            "tap" | "long_press" => {
                match object.get("target").and_then(serde_json::Value::as_str) {
                    Some("node") => &["operation", "target", "node_ref", "lease_id", "observe"],
                    Some("coordinate") => &[
                        "operation",
                        "target",
                        "observation_id",
                        "x",
                        "y",
                        "lease_id",
                        "observe",
                    ],
                    _ => return Err(de::Error::custom("unknown visual interaction target")),
                }
            }
            "multi_tap" => match object.get("target").and_then(serde_json::Value::as_str) {
                Some("node") => &[
                    "operation",
                    "target",
                    "node_ref",
                    "count",
                    "lease_id",
                    "observe",
                ],
                Some("coordinate") => &[
                    "operation",
                    "target",
                    "observation_id",
                    "x",
                    "y",
                    "count",
                    "lease_id",
                    "observe",
                ],
                _ => return Err(de::Error::custom("unknown visual interaction target")),
            },
            "pinch" => &[
                "operation",
                "observation_id",
                "x",
                "y",
                "scale",
                "duration_ms",
                "lease_id",
                "observe",
            ],
            "rotate" => &[
                "operation",
                "observation_id",
                "x",
                "y",
                "degrees",
                "duration_ms",
                "lease_id",
                "observe",
            ],
            "swipe" | "drag" => &[
                "operation",
                "observation_id",
                "from_x",
                "from_y",
                "to_x",
                "to_y",
                "duration_ms",
                "lease_id",
                "observe",
            ],
            "text" => &[
                "operation",
                "text",
                "node_ref",
                "observation_id",
                "lease_id",
                "observe",
            ],
            "key" => &[
                "operation",
                "key_code",
                "meta_state",
                "observation_id",
                "lease_id",
                "observe",
            ],
            _ => return Err(de::Error::custom("unknown visual interaction operation")),
        };
        if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(de::Error::custom(format!(
                "{key} does not belong here; this {operation} takes {}",
                allowed.join(", ")
            )));
        }
        serde_json::from_value::<VisualInteractWire>(value)
            .map(Into::into)
            .map_err(de::Error::custom)
    }
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualViewResult {
    pub image_ref: String,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualInteractResult {
    pub delivered: True,
    pub operation: String,
    pub target: InteractionTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_class: Option<ExecutionClass>,
    /// Second screen only: whether its picture moved after the input. False often means the input missed; observe before repeating it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_changed: Option<bool>,
    /// With `observe`: the screen after this input, with fresh references.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<VisualObserveResult>,
    /// Why `observation` is missing. The input itself was delivered; do not repeat it, observe instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_unavailable_reason: Option<String>,
}

pub const VISUAL_SEQUENCE_STEPS: usize = 30;
string_enum!(VisualStepOperation{Tap=>"tap",LongPress=>"long_press",ScrollTo=>"scroll_to",MultiTap=>"multi_tap",Swipe=>"swipe",Drag=>"drag",Pinch=>"pinch",Rotate=>"rotate",Text=>"text",Key=>"key"});
/// One input of a sequence. tap and long_press need `node_ref`, or `observation_id` with `label` or with `x` and `y`; scroll_to scrolls the page until the control with `label` is on the screen; multi_tap needs `count` with `node_ref`, or with `observation_id`, `x` and `y`; swipe and drag need `observation_id`, `from_x`, `from_y`, `to_x` and `to_y`; pinch needs `observation_id`, `x`, `y` and `scale`, and rotate `degrees` instead of `scale`; text needs `text` with `node_ref` or `observation_id`; key needs `key`, or `key_code`, and `observation_id`. An `observation_id` that all steps share can be given once, beside `steps`.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields, rename = "VisualSequenceStep")]
#[allow(dead_code)]
struct VisualSequenceStepSchema {
    operation: VisualStepOperation,
    /// The whole text or description of the control, as the screen shows it. It is looked for when the step runs, for up to 5 seconds, so it may be on a page that an earlier step opens.
    #[schemars(default, length(min = 1, max = 1024))]
    label: Option<String>,
    /// scroll_to only: `down`, the default, looks further towards the end of the page, `up` towards its start.
    #[schemars(default)]
    direction: Option<ReadDirection>,
    /// A control from an observation.
    #[schemars(default)]
    node_ref: Option<String>,
    /// The observation that the coordinates, or the app to type into, were chosen from. A step with `label` needs it, so that no other app is pressed; on the second screen one in any step of the sequence is enough.
    #[schemars(default)]
    observation_id: Option<UuidV4>,
    #[schemars(default)]
    x: Option<u32>,
    #[schemars(default)]
    y: Option<u32>,
    #[schemars(default)]
    from_x: Option<u32>,
    #[schemars(default)]
    from_y: Option<u32>,
    #[schemars(default)]
    to_x: Option<u32>,
    #[schemars(default)]
    to_y: Option<u32>,
    /// How long the fingers move: 300 for swipe and drag, 500 for pinch and rotate when left out.
    #[schemars(default, range(min = 1, max = 10000))]
    duration_ms: Option<u64>,
    /// multi_tap only: 2 is a double tap.
    #[schemars(default, range(min = 2, max = 20))]
    count: Option<u32>,
    /// pinch only: above 1 zooms in, below 1 out.
    #[schemars(default, range(min = 0.2, max = 5.0))]
    scale: Option<f64>,
    /// rotate only: positive is clockwise.
    #[schemars(default, range(min = -360, max = 360))]
    degrees: Option<i32>,
    /// Text to enter. On the second screen it replaces what the editor holds.
    #[schemars(default)]
    text: Option<String>,
    /// The key by its name.
    #[schemars(default)]
    key: Option<VisualKey>,
    /// Android key code, for a key that `key` does not name.
    #[schemars(default)]
    key_code: Option<i32>,
    #[schemars(default)]
    meta_state: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "VisualSequenceWire")]
pub struct VisualSequenceInput {
    pub steps: Vec<VisualSequenceStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<UuidV4>,
    pub observe: bool,
}

impl JsonSchema for VisualSequenceInput {
    fn schema_name() -> Cow<'static, str> {
        VisualSequenceWire::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        VisualSequenceWire::json_schema(generator)
    }
}

/// Several inputs in one call, for when you know the next ones: pressing a row of keys, filling in a form, opening a menu and choosing from it, or using controls that soon hide again. Each step is checked like a single interact and waits for its control to appear, and scroll_to brings one onto the screen that is further along the page; the sequence stops at the first one that cannot be delivered, for example because the page changed or the user took over.
#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "VisualSequenceInput")]
struct VisualSequenceWire {
    /// The inputs in order, at most 30, for example [{"operation":"tap","label":"More"},{"operation":"scroll_to","label":"Full screen"},{"operation":"tap","label":"Full screen"}]. All of them act on one screen; references may come from different observations of it.
    #[schemars(with = "Vec<VisualSequenceStepSchema>", length(min = 1, max = 30))]
    steps: Vec<serde_json::Map<String, serde_json::Value>>,
    /// The observation of every step that names neither its own nor a node_ref.
    #[serde(default)]
    observation_id: Option<UuidV4>,
    /// Lease taken with `visual.lease`; required while a lease is held.
    #[serde(default)]
    lease_id: Option<UuidV4>,
    /// Return the screen's controls as they are after the last step, in `observation`. It brings no screenshot.
    #[serde(default = "yes")]
    observe: bool,
}

impl TryFrom<VisualSequenceWire> for VisualSequenceInput {
    type Error = String;

    fn try_from(wire: VisualSequenceWire) -> Result<Self, String> {
        Ok(Self {
            steps: sequence_steps(wire.steps, wire.observation_id.as_ref())?,
            lease_id: wire.lease_id,
            observe: wire.observe,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum VisualSequenceStep {
    Label(VisualLabelStep),
    Interact(VisualInteractInput),
}
string_enum!(VisualLabelOperation{Tap=>"tap",LongPress=>"long_press",ScrollTo=>"scroll_to"});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualLabelStep {
    pub operation: VisualLabelOperation,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<ReadDirection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_id: Option<UuidV4>,
}

fn sequence_steps(
    steps: Vec<serde_json::Map<String, serde_json::Value>>,
    shared: Option<&UuidV4>,
) -> Result<Vec<VisualSequenceStep>, String> {
    use serde_json::{Map, Value};

    if !(1..=VISUAL_SEQUENCE_STEPS).contains(&steps.len()) {
        return Err("a sequence has 1 to 30 steps".to_owned());
    }
    let decode = |mut step: Map<String, Value>| {
        if step.contains_key("lease_id") || step.contains_key("observe") {
            return Err("lease_id and observe belong to the sequence".to_owned());
        }
        if let Some(shared) = shared
            && !step.contains_key("node_ref")
        {
            step.entry("observation_id")
                .or_insert_with(|| shared.as_str().into());
        }
        let scrolls = step.get("operation").and_then(Value::as_str) == Some("scroll_to");
        if scrolls && !step.contains_key("label") {
            return Err("scroll_to needs the label to look for".to_owned());
        }
        if !scrolls && step.contains_key("direction") {
            return Err("direction belongs to scroll_to".to_owned());
        }
        if step.contains_key("label") {
            if step.contains_key("node_ref") {
                return Err("give label or node_ref, not both".to_owned());
            }
            let step: VisualLabelStep =
                serde_json::from_value(Value::Object(step)).map_err(|error| error.to_string())?;
            if step.label.trim().is_empty() || step.label.len() > 1024 {
                return Err("a label has 1 to 1024 bytes".to_owned());
            }
            return Ok(VisualSequenceStep::Label(step));
        }
        serde_json::from_value(Value::Object(step))
            .map(VisualSequenceStep::Interact)
            .map_err(|error| error.to_string())
    };
    (1..)
        .zip(steps)
        .map(|(number, step)| decode(step).map_err(|reason| format!("step {number}: {reason}")))
        .collect()
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualSequenceResult {
    /// How many steps were delivered, counted from the first. Do not repeat them.
    pub delivered: u32,
    /// Present when the sequence ended before its last step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<VisualSequenceStop>,
    /// Second screen only: the delivered steps, counted from 1, after which its picture did not move. Such a step often missed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchanged_steps: Vec<u32>,
    /// With `observe`: the screen after the last delivered step, with fresh references.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<VisualObserveResult>,
    /// Why `observation` is missing. The delivered steps stay delivered; observe instead of repeating them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_unavailable_reason: Option<String>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualSequenceStop {
    /// The first step that was not delivered, counted from 1.
    pub step: u32,
    pub code: ErrorCode,
    pub reason: String,
}

string_enum!(ReadDirection{Down=>"down",Up=>"up"});
#[allow(clippy::derivable_impls)]
impl Default for ReadDirection {
    fn default() -> Self {
        Self::Down
    }
}
string_enum!(ReadListEnd{End=>"end",PageLimit=>"page_limit",TimeLimit=>"time_limit",SizeLimit=>"size_limit",Interrupted=>"interrupted"});
/// Read a list, chat or article that is longer than the screen, in one call. It scrolls the largest scrolling area of the page by itself, starting where the page stands now, and returns each text once and in order. Pictures and pages that tell no text need screenshots instead.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualReadListInput {
    /// An observation of the app to read. Reading ends when another app comes in front.
    pub observation_id: UuidV4,
    /// `down` reads on towards the end; `up` reads back, as for the earlier messages of a chat.
    #[serde(default)]
    pub direction: ReadDirection,
    /// How many screens to read at most. Ask for few when you need only the first entries.
    #[serde(default = "d10")]
    #[schemars(range(min = 1, max = 30))]
    pub max_pages: u32,
    /// Lease taken with `visual.lease`; required while a lease is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<UuidV4>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualReadListResult {
    /// The texts from top to bottom, whichever direction was read.
    pub lines: Vec<String>,
    pub pages: u32,
    /// `end`: the page does not scroll further. After a limit, call again with the same observation_id to go on; the page now shown is read again first.
    pub ended: ReadListEnd,
    /// Why reading was interrupted. What was read before is complete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Pages, counted from 1 in reading order, that share no text with the page before: lines between the two may be missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unjoined_pages: Vec<u32>,
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum AndroidCall {
    #[serde(rename = "package")]
    Package(AndroidPackageInput),
    #[serde(rename = "launch")]
    Launch(AndroidLaunchInput),
    #[serde(rename = "intent")]
    Intent(AndroidIntentInput),
    #[serde(rename = "clipboard")]
    Clipboard(AndroidClipboardInput),
    #[serde(rename = "notification")]
    Notification(AndroidNotificationInput),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum AndroidPackageInput {
    #[serde(rename = "inspect")]
    Inspect { package_name: String },
    /// List installed apps, each with the name the phone shows under its icon.
    #[serde(rename = "list")]
    List {
        /// Only the apps whose name contains this, system apps included, or whose package name does when no app has such a name. The name in the phone's language and the English one both work.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1, max = 100))]
        query: Option<String>,
        /// Whether a list without `query` includes system apps.
        #[serde(default)]
        include_system: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        after_package: Option<String>,
        #[serde(default = "d100")]
        #[schemars(range(min = 1, max = 200))]
        limit: u32,
    },
    /// Close an app completely, wherever it is open.
    #[serde(rename = "force_stop")]
    ForceStop { package_name: String },
    /// Install an app, or update it and keep its data, from an APK file on the phone. The user sees no confirmation, so install only what they asked for. Split packages (.apks, .xapk) are not supported.
    #[serde(rename = "install")]
    Install {
        /// Absolute path of the APK on the phone, for example one that filesystem download saved to /sdcard/Download.
        path: String,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum AndroidLaunchInput {
    /// Open an app. It opens on the second screen, where you work without taking the user's screen, and returns what it shows in `observation`; a phone without one opens it on the main screen. An app the user has open in the background comes with their page and goes back when you close the second screen; one they have in front is refused.
    #[serde(rename = "package")]
    Package {
        /// The app's exact package name or, on the second screen only, its name as the phone shows it under its icon. Package names differ between phones, so do not guess one.
        package_name: String,
        /// Set `main` when the user wants the app in front of them. In an automation, apps always open on the main screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen: Option<VisualScreen>,
    },
    /// Open one activity in front of the user on the main screen.
    #[serde(rename = "component")]
    Component {
        package_name: String,
        class_name: String,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum IntentExtraValue {
    Boolean(bool),
    Integer(i64),
    String(String),
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum AndroidIntentInput {
    #[serde(rename = "view")]
    View {
        data_uri: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
    },
    #[serde(rename = "explicit_activity")]
    ExplicitActivity {
        package_name: String,
        class_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data_uri: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        extras: Option<BTreeMap<String, IntentExtraValue>>,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum AndroidClipboardInput {
    #[serde(rename = "read")]
    Read {},
    #[serde(rename = "write")]
    Write { text: String },
    #[serde(rename = "clear")]
    Clear {},
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "operation")]
pub enum AndroidNotificationInput {
    #[serde(rename = "list")]
    List {
        #[serde(default = "d50")]
        #[schemars(range(min = 1, max = 100))]
        limit: u32,
    },
    #[serde(rename = "get")]
    Get { notification_ref: String },
    #[serde(rename = "dismiss")]
    Dismiss { notification_ref: String },
    /// Send the user a notification in DroidBridge's name, for example when a long task is done.
    #[serde(rename = "post")]
    Post {
        #[schemars(length(min = 1, max = 100))]
        title: String,
        #[schemars(length(min = 1, max = 1000))]
        text: String,
    },
    #[serde(rename = "invoke_action")]
    InvokeAction {
        notification_ref: String,
        #[schemars(range(max = 31))]
        action_index: u8,
        /// The reply, for an action whose `requires_remote_input` is true; other actions take none.
        /// It is handed to the app, which decides whether to send it: list again to see the outcome.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1))]
        text: Option<String>,
    },
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFact {
    pub package_name: String,
    /// The name under its icon, for an app that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_code: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launchable: Option<bool>,
}
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchResult {
    pub launched: True,
    pub package_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<ComponentName>,
    /// `confirmed`: Android reports the requested app displayed in front. `other_app`: it
    /// reports `foreground_component` from another app in front, such as a permission dialog.
    /// `unverified`: DroidBridge could not observe the foreground and Android may have blocked
    /// the start; observe the screen first.
    pub foreground: ForegroundCheck,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground_component: Option<ComponentName>,
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", content = "input")]
pub enum AutomationCall {
    #[serde(rename = "list")]
    List(AutomationListInput),
    #[serde(rename = "get")]
    Get(AutomationGetInput),
    #[serde(rename = "save")]
    Save(Box<AutomationSaveInput>),
    #[serde(rename = "set_enabled")]
    SetEnabled(AutomationSetEnabledInput),
    #[serde(rename = "delete")]
    Delete(AutomationDeleteInput),
    #[serde(rename = "run")]
    Run(AutomationRunInput),
}
pub const ROOT_TOOL_ORDER: [MotherTool; 8] = [
    MotherTool::Context,
    MotherTool::Filesystem,
    MotherTool::Command,
    MotherTool::Network,
    MotherTool::Visual,
    MotherTool::Android,
    MotherTool::Automation,
    MotherTool::TaskControl,
];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActionSpec {
    pub tool: &'static str,
    pub action: &'static str,
    pub automation_compatible: bool,
    pub capability_requirement: &'static str,
}

pub const ACTION_SPECS: [ActionSpec; 35] = [
    ActionSpec {
        tool: "context",
        action: "status",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "context",
        action: "catalog",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "context",
        action: "diagnostics",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "filesystem",
        action: "inspect",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "filesystem",
        action: "read",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "filesystem",
        action: "write",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "filesystem",
        action: "manage",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "filesystem",
        action: "download",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "filesystem",
        action: "archive",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "command",
        action: "run",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "network",
        action: "inspect",
        automation_compatible: false,
        capability_requirement: "network.inspect",
    },
    ActionSpec {
        tool: "network",
        action: "capture",
        automation_compatible: false,
        capability_requirement: "network.capture",
    },
    ActionSpec {
        tool: "network",
        action: "packet",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "network",
        action: "diagnose",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "observe",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "view",
        automation_compatible: false,
        capability_requirement: "visual.image",
    },
    ActionSpec {
        tool: "visual",
        action: "interact",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "sequence",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "read_list",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "lease",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "visual",
        action: "second_screen",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "android",
        action: "package",
        automation_compatible: false,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "android",
        action: "launch",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "android",
        action: "intent",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "android",
        action: "clipboard",
        automation_compatible: true,
        capability_requirement: "dynamic",
    },
    ActionSpec {
        tool: "android",
        action: "notification",
        automation_compatible: true,
        capability_requirement: "android.notification_access",
    },
    ActionSpec {
        tool: "automation",
        action: "list",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "automation",
        action: "get",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "automation",
        action: "save",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "automation",
        action: "set_enabled",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "automation",
        action: "delete",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "automation",
        action: "run",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "task_control",
        action: "list",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "task_control",
        action: "get",
        automation_compatible: false,
        capability_requirement: "none",
    },
    ActionSpec {
        tool: "task_control",
        action: "cancel",
        automation_compatible: false,
        capability_requirement: "none",
    },
];
