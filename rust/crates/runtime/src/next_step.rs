//! What an AI client should do next about a call that failed. A client that only sees a code
//! guesses; one told the next step takes it.

use serde_json::{Map, Value};

/// An error reason that says by itself what to do about it. Both are one item, so that neither is
/// changed without the other.
#[derive(Clone, Copy, Debug)]
pub struct AdvisedReason {
    pub reason: &'static str,
    pub guidance: &'static str,
}

/// Adds the next step to a Runtime failure that does not already say it. Only failures with a
/// concrete next step get one, and a message the Runtime wrote itself is never replaced.
pub(crate) fn with_next_step(mut error: Value, arguments: &Map<String, Value>) -> Value {
    let Some(object) = error.as_object_mut() else {
        return error;
    };
    if object.contains_key("message") {
        return error;
    }
    let code = object
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let step = object
        .get("details")
        .and_then(|details| details.get("reason"))
        .and_then(Value::as_str)
        .and_then(by_reason)
        .or_else(|| by_call(code, arguments))
        .or_else(|| by_code(code));
    if let Some(step) = step {
        object.insert("message".to_owned(), Value::from(step));
    }
    error
}

/// Says that the screen had changed and shows it as it is now, in the one field of an error that
/// every client gives its model.
pub(crate) fn with_screen(mut error: Value, seen: &contract::VisualObserveResult) -> Value {
    if let Some(object) = error.as_object_mut() {
        let shown = crate::visual_text::observation_text(seen);
        object.insert(
            "message".to_owned(),
            Value::from(format!("{SCREEN_MOVED_ON}\n{shown}")),
        );
    }
    error
}

const SCREEN_MOVED_ON: &str = concat!(
    "The screen changed after that observation, so this was refused. Below is the screen as it is ",
    "now: go on from it and its references, without observing again. The step may be done already. ",
    "If other agents work on this phone too, take turns with visual lease. If the control only hid ",
    "by itself, as a player's buttons do, send one visual sequence instead: the tap that brings it ",
    "back, then the control by label."
);

fn by_reason(reason: &str) -> Option<&'static str> {
    crate::visual::second_screen_guidance(reason)
        .or_else(|| advice(crate::visual::ADVISED, reason))
        .or_else(|| advice(crate::android::ADVISED, reason))
        .or_else(|| {
            advice(
                &[
                    crate::EDITOR_REFUSED_TEXT,
                    crate::core::STORE_BUSY,
                    crate::TEXT_LEFT_ON_CLIPBOARD,
                    crate::filesystem::NO_EXCHANGE,
                ],
                reason,
            )
        })
}

pub(crate) fn advice(among: &[AdvisedReason], reason: &str) -> Option<&'static str> {
    among
        .iter()
        .find(|advised| advised.reason == reason)
        .map(|advised| advised.guidance)
}

/// What a code means for the call that got it.
fn by_call(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let action = arguments.get("action")?.as_str()?;
    let input = arguments.get("input")?;
    let field = |name: &str| input.get(name)?.as_str();
    let names_node = input.get("node_ref").is_some();
    let on_main_screen = field("screen") == Some("main");
    let on_path = input.pointer("/target/type").and_then(Value::as_str) == Some("path");
    Some(match (code, action, field("operation")) {
        // The second screen has one backend, so a missing one is named.
        ("CAPABILITY_UNAVAILABLE", "second_screen", _) => NO_SECOND_SCREEN,
        ("CAPABILITY_UNAVAILABLE", "observe", _)
        | ("CAPABILITY_UNAVAILABLE", "launch", Some("package"))
            if !on_main_screen =>
        {
            NO_SECOND_SCREEN
        }
        // Typing fails because the target is no editor or because none has input focus. Focusing
        // one is left to the caller: nothing an unfocused input exposes tells it apart from a
        // control that acts when tapped.
        ("UNSUPPORTED", "interact", Some("text")) if names_node => concat!(
            "That node does not accept text. If it is an input's placeholder, tap it to focus ",
            "the editor, observe again, then send text without node_ref to type into the focused ",
            "editor."
        ),
        ("CAPABILITY_UNAVAILABLE", "interact", Some("text")) if !names_node => concat!(
            "No editor has input focus. Observe, tap the input field, then send the text again ",
            "without node_ref. If that still fails, call context status to check text input."
        ),
        // An App in the background is shown an empty clipboard, which says nothing about what it
        // holds.
        ("CAPABILITY_UNAVAILABLE", "clipboard", Some("read")) => concat!(
            "Android showed DroidBridge nothing, which it does to every app in the background: the ",
            "clipboard may well hold text. With Shizuku running and DroidBridge authorized in it, it ",
            "can be read. Tell the user, or ask them for the text."
        ),
        // Android shows an App only some of the others, and lets it list or stop none.
        ("CAPABILITY_UNAVAILABLE", "package", _) => concat!(
            "Listing or stopping apps, and looking up one that Android hides from DroidBridge, needs ",
            "Shizuku. Ask the user to start Shizuku and authorize DroidBridge in it. Without it, ",
            "android launch with screen=\"main\" still opens an app by its package name."
        ),
        ("STALE_REFERENCE", "notification", _) => concat!(
            "That notification is gone or has changed, as many do once they are answered. List the ",
            "notifications again and use the new reference."
        ),
        // Neither an app nor a path is a reference that could have expired.
        ("NOT_FOUND", "launch", Some("package")) => concat!(
            "No app with that package name can be opened. The main screen takes only a package ",
            "name, not the name under the icon: find it with android package list."
        ),
        ("NOT_FOUND", "launch", Some("component")) => {
            "No activity with that package_name and class_name can be opened."
        }
        ("NOT_FOUND", _, Some("mkdir")) => {
            "The folder it should go into does not exist. Set parents=true to create that one too."
        }
        ("NOT_FOUND", _, Some("copy" | "move")) => "Nothing exists at source.",
        ("NOT_FOUND", ..) if on_path => "Nothing exists at this path.",
        ("NOT_EMPTY", "manage", Some("delete")) => concat!(
            "This folder is not empty and nothing was deleted. Set recursive=true to delete it ",
            "with everything in it."
        ),
        ("NOT_EMPTY", "manage", Some("copy" | "move")) => {
            "source is a folder. Set recursive=true to take everything in it along."
        }
        ("ALREADY_EXISTS", "manage", Some("mkdir")) => {
            "Something with this name exists already, so nothing was created."
        }
        ("ALREADY_EXISTS", "manage" | "archive" | "download", _) => concat!(
            "Something exists at the destination and nothing was changed. Set overwrite=true to ",
            "replace it, or choose another name."
        ),
        _ => return None,
    })
}

const NO_SECOND_SCREEN: &str = concat!(
    "The second screen is not available: DroidBridge's backend for it, Shizuku in the App ",
    "edition, has to be running and authorized. Tell the user. To go on meanwhile on the ",
    "screen in front of them, use screen=\"main\" with android launch and visual observe."
);

/// What a code means for any call.
fn by_code(code: &str) -> Option<&'static str> {
    Some(match code {
        "STALE_REFERENCE" => concat!(
            "The screen changed after that observation, or that observation could not address the ",
            "screen (see its interact facts). Call visual observe again and act on the new ",
            "observation's references. If the control only hid by itself, as a player's buttons do, ",
            "send one visual sequence instead: the tap that brings it back, then the control by label."
        ),
        "STALE_AUTHORITY" => concat!(
            "The display or execution backend changed while this call was handled. Observe or ",
            "query again, then retry with fresh values."
        ),
        "CAPABILITY_UNAVAILABLE" => concat!(
            "That capability is not available right now. Call context status to see which ",
            "capabilities are available and why."
        ),
        "UNSUPPORTED" => concat!(
            "The current backend does not support this. Call context status to see what this ",
            "device supports, or choose another action."
        ),
        "RUN_AS_UNAVAILABLE" => concat!(
            "That run_as identity is not available. Call context status and use an identity it ",
            "lists as available."
        ),
        "PERMISSION_DENIED" => concat!(
            "The device refused this operation. Call context status to see which permission or ",
            "backend it needs."
        ),
        "NOT_FOUND" => {
            "The referenced item does not exist or has expired. Obtain a fresh reference first."
        }
        "TIMEOUT" => concat!(
            "It did not finish in time. For a long command, set a larger timeout_ms (root allows ",
            "up to 3600000) and run it with as_task, following the task with task_control."
        ),
        "RESOURCE_LIMIT" => concat!(
            "A size or count limit was reached. Ask for less, for example fewer nodes, no image ",
            "or a smaller file."
        ),
        "HOST_TRANSITION_PENDING" => {
            "DroidBridge is being updated or reset. Retry in a few seconds."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stale_reference_names_what_to_read_again() {
        let message = |action: &str| {
            let arguments = json!({"action": action, "input": {"operation": "get"}});
            let error = with_next_step(
                json!({"code": "STALE_REFERENCE"}),
                arguments.as_object().unwrap(),
            );
            error["message"].as_str().unwrap().to_owned()
        };
        assert!(message("notification").contains("List the notifications again"));
        assert!(message("interact").contains("Call visual observe again"));
    }

    #[test]
    fn a_full_store_is_not_answered_with_asking_for_less() {
        let arguments = json!({"action": "run", "input": {"command": "true"}});
        let error = with_next_step(
            json!({"code": "RESOURCE_LIMIT", "details": {"reason": crate::core::STORE_BUSY.reason}}),
            arguments.as_object().unwrap(),
        );
        assert_eq!(error["message"], crate::core::STORE_BUSY.guidance);
    }

    #[test]
    fn text_a_password_field_refused_names_what_it_takes() {
        let arguments =
            json!({"action": "interact", "input": {"operation": "text", "text": "中文"}});
        let error = with_next_step(
            json!({"code": "UNSUPPORTED", "details": {"reason": crate::EDITOR_REFUSED_TEXT.reason}}),
            arguments.as_object().unwrap(),
        );
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("password field")
        );
    }

    #[test]
    fn a_text_no_control_has_is_not_called_an_expired_reference() {
        let arguments = json!({"action": "sequence", "input": {"steps": []}});
        let error = with_next_step(
            json!({"code": "NOT_FOUND",
                "details": {"reason": "no control on the screen has exactly this text or description"}}),
            arguments.as_object().unwrap(),
        );
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .starts_with("No control has")
        );
    }

    #[test]
    fn an_app_that_was_not_found_is_not_called_an_expired_reference() {
        let message = |action: &str, operation: &str| {
            let arguments = json!({"action": action, "input": {"operation": operation}});
            let error =
                with_next_step(json!({"code": "NOT_FOUND"}), arguments.as_object().unwrap());
            error["message"].as_str().unwrap().to_owned()
        };
        assert!(message("launch", "package").contains("android package list"));
        assert!(message("launch", "component").contains("class_name"));
        assert!(message("notification", "get").contains("has expired"));
    }

    #[test]
    fn a_screen_that_could_not_be_read_is_not_called_changed() {
        let arguments = json!({"action": "interact", "input": {"operation": "tap"}});
        let error = with_next_step(
            json!({
                "code": "CAPABILITY_UNAVAILABLE",
                "details": {"reason": crate::screen_reader_busy().reason}
            }),
            arguments.as_object().unwrap(),
        );
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("close that program"), "{message}");
    }
}
