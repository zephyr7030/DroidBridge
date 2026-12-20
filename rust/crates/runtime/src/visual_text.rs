//! The model-facing text of a `visual.observe` result: one line per control instead of the JSON
//! object, which carries false flags, package names and full class names for every node.

use contract::{
    VisualInteractResult, VisualNode, VisualObserveResult, VisualScreen, VisualSecondScreenResult,
    VisualSequenceResult,
};
use std::fmt::Write;

/// What became of an input, then the screen it led to.
pub(crate) fn interaction_text(mut result: VisualInteractResult) -> Option<String> {
    let observation = result.observation.take();
    with_observation(&result, observation)
}

pub(crate) fn sequence_text(mut result: VisualSequenceResult) -> Option<String> {
    let observation = result.observation.take();
    with_observation(&result, observation)
}

pub(crate) fn second_screen_text(mut result: VisualSecondScreenResult) -> Option<String> {
    let observation = result.observation.take();
    with_observation(&result, observation)
}

fn with_observation(
    result: &impl serde::Serialize,
    observation: Option<VisualObserveResult>,
) -> Option<String> {
    let mut text = serde_json::to_string(result).ok()?;
    if let Some(observation) = observation {
        text.push('\n');
        text.push_str(&observation_text(&observation));
    }
    Some(text)
}

pub(crate) fn observation_text(result: &VisualObserveResult) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "observation_id: {}", result.observation_id.as_str());
    let screen = match result.screen {
        VisualScreen::Main => "main",
        VisualScreen::Second => "second",
    };
    let _ = writeln!(text, "screen: {screen}");
    if let Some(notice) = &result.notice {
        let _ = writeln!(text, "notice: {notice}");
    }
    if let Some(foreground) = &result.foreground {
        let package = foreground.package.as_deref().unwrap_or("unknown");
        match &foreground.activity {
            Some(activity) => {
                let _ = writeln!(text, "foreground: {package}/{activity}");
            }
            None => {
                let _ = writeln!(text, "foreground: {package}");
            }
        }
    }
    let display = &result.display;
    let _ = writeln!(
        text,
        "display: {}x{}, rotation {}",
        display.width, display.height, display.rotation
    );
    let interact = &result.interact;
    let coordinate = if interact.coordinate {
        "coordinate targets"
    } else {
        "no coordinate targets"
    };
    match &interact.node_unavailable_reason {
        Some(reason) => {
            let _ = writeln!(
                text,
                "interact: {coordinate}; node targets unavailable ({reason}); valid {} ms",
                interact.ttl_ms
            );
        }
        None => {
            let _ = writeln!(
                text,
                "interact: {coordinate} and node targets; valid {} ms",
                interact.ttl_ms
            );
        }
    }
    match (&result.image_ref, &result.image_unavailable_reason) {
        (Some(image), _) => {
            let format = result
                .image_format
                .as_ref()
                .and_then(|format| serde_json::to_value(format).ok())
                .and_then(|format| format.as_str().map(str::to_owned));
            match format {
                Some(format) => {
                    let _ = writeln!(text, "image: {image} ({format})");
                }
                None => {
                    let _ = writeln!(text, "image: {image}");
                }
            }
        }
        (None, Some(reason)) => {
            let _ = writeln!(text, "image unavailable: {reason}");
        }
        (None, None) => {}
    }
    if let Some(reason) = &result.nodes_unavailable_reason {
        let _ = writeln!(text, "nodes unavailable: {reason}");
    }
    let Some(nodes) = &result.nodes else {
        return text;
    };
    let foreground = result
        .foreground
        .as_ref()
        .and_then(|foreground| foreground.package.as_deref());
    let truncated = if result.nodes_truncated == Some(true) {
        "; the node list was truncated"
    } else {
        ""
    };
    let _ = writeln!(text, "nodes: {} listed{truncated}", nodes.len());
    for node in nodes {
        let _ = writeln!(text, "{}", node_line(node, foreground));
    }
    text
}

fn node_line(node: &VisualNode, foreground: Option<&str>) -> String {
    let mut line = String::new();
    if let Some(node_ref) = &node.node_ref {
        let _ = write!(line, "{node_ref} ");
    }
    let class = node
        .class_name
        .as_deref()
        .map(|class| class.rsplit('.').next().unwrap_or(class))
        .unwrap_or("View");
    line.push_str(class);
    if let Some(text) = node.text.as_deref().filter(|text| !text.is_empty()) {
        let _ = write!(line, " {}", quoted(text));
    }
    if let Some(description) = node
        .content_description
        .as_deref()
        .filter(|description| !description.is_empty())
    {
        let _ = write!(line, " desc={}", quoted(description));
    }
    if let Some(id) = node.resource_id.as_deref().filter(|id| !id.is_empty()) {
        let owner = node.package_name.as_deref().or(foreground);
        let short = owner
            .and_then(|owner| id.strip_prefix(owner))
            .and_then(|rest| rest.strip_prefix(":id/"))
            .unwrap_or(id);
        let _ = write!(line, " id={short}");
    }
    let bounds = &node.bounds;
    let _ = write!(
        line,
        " [{},{},{},{}]",
        bounds.left, bounds.top, bounds.right, bounds.bottom
    );
    for (flag, name) in [
        (node.clickable, "clickable"),
        (node.long_clickable, "long_clickable"),
        (node.scrollable, "scrollable"),
        (node.editable, "editable"),
        (node.checkable, "checkable"),
        (node.checked, "checked"),
        (node.selected, "selected"),
        (node.focused, "focused"),
        (node.password, "password"),
    ] {
        if flag == Some(true) {
            let _ = write!(line, " {name}");
        }
    }
    if node.enabled == Some(false) {
        line.push_str(" disabled");
    }
    line
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).expect("a string always encodes as JSON")
}

#[cfg(test)]
mod tests {
    use super::observation_text;
    use contract::{UuidV4, VisualNode, VisualObserveResult};

    fn node(bounds: [i32; 4]) -> VisualNode {
        serde_json::from_value(serde_json::json!({
            "bounds": {
                "left": bounds[0], "top": bounds[1], "right": bounds[2], "bottom": bounds[3]
            }
        }))
        .unwrap()
    }

    #[test]
    fn controls_are_one_line_each() {
        let mut button = node([0, 100, 200, 180]);
        button.node_ref = Some("n4".to_owned());
        button.class_name = Some("android.widget.Button".to_owned());
        button.text = Some("确定\n继续".to_owned());
        button.resource_id = Some("com.example:id/confirm".to_owned());
        button.clickable = Some(true);
        button.enabled = Some(false);
        button.checkable = Some(false);
        let mut label = node([0, 0, 1080, 90]);
        label.class_name = Some("android.widget.TextView".to_owned());
        label.content_description = Some("标题".to_owned());
        label.resource_id = Some("android:id/title".to_owned());
        let result: VisualObserveResult = serde_json::from_value(serde_json::json!({
            "observation_id": UuidV4::parse("00000000-0000-4000-8000-000000000001".to_owned())
                .unwrap(),
            "observed_at": "2026-12-14T00:00:00.000Z",
            "display": {"width": 1080, "height": 2400, "rotation": 0},
            "interact": {"coordinate": true, "node_unavailable_reason": "NODE_TARGETS_UNSUPPORTED", "ttl_ms": 30000},
            "foreground": {"package": "com.example", "activity": ".Main"},
            "image_unavailable_reason": "NOT_REQUESTED",
            "screen": "second",
            "nodes": [button, label],
        }))
        .unwrap();
        assert_eq!(
            observation_text(&result),
            "observation_id: 00000000-0000-4000-8000-000000000001\n\
             screen: second\n\
             foreground: com.example/.Main\n\
             display: 1080x2400, rotation 0\n\
             interact: coordinate targets; node targets unavailable (NODE_TARGETS_UNSUPPORTED); valid 30000 ms\n\
             image unavailable: NOT_REQUESTED\n\
             nodes: 2 listed\n\
             n4 Button \"确定\\n继续\" id=confirm [0,100,200,180] clickable disabled\n\
             TextView desc=\"标题\" id=android:id/title [0,0,1080,90]\n"
        );
    }
}
