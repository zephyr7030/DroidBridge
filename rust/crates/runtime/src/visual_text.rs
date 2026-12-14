//! The model-facing text of a `visual.observe` result: one line per control instead of the JSON
//! object, which carries false flags, package names and full class names for every node. The
//! structured result stays complete; only nodes a model could not see or act on are left out
//! here, and their number is stated.

use contract::{NodeBounds, VisualNode, VisualObserveResult};
use std::fmt::Write;

pub(crate) fn observation_text(result: &VisualObserveResult) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "observation_id: {}", result.observation_id.as_str());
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
    let mut listed = Vec::new();
    let mut invisible = 0_usize;
    let mut containers = 0_usize;
    for node in nodes {
        if !visible(&node.bounds, display.width, display.height) {
            invisible += 1;
        } else if is_plain_container(node) {
            containers += 1;
        } else {
            listed.push(node_line(node, foreground));
        }
    }
    let mut summary = format!("nodes: {} listed", listed.len());
    if invisible > 0 {
        let _ = write!(summary, "; {invisible} without a visible area not listed");
    }
    if containers > 0 {
        let _ = write!(
            summary,
            "; {containers} layout containers without text, id or action not listed"
        );
    }
    if result.nodes_truncated == Some(true) {
        summary.push_str("; the node list was truncated");
    }
    let _ = writeln!(text, "{summary}");
    for line in listed {
        let _ = writeln!(text, "{line}");
    }
    text
}

/// Whether some of the node lies on the display. A node with no area, or one scrolled off the
/// display, shows nothing a model could read or tap.
fn visible(bounds: &NodeBounds, width: u32, height: u32) -> bool {
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let height = i32::try_from(height).unwrap_or(i32::MAX);
    let left = bounds.left.max(0);
    let top = bounds.top.max(0);
    let right = bounds.right.min(width);
    let bottom = bounds.bottom.min(height);
    left < right && top < bottom
}

fn is_plain_container(node: &VisualNode) -> bool {
    let flagged = |flag: Option<bool>| flag == Some(true);
    node.text.as_deref().is_none_or(str::is_empty)
        && node
            .content_description
            .as_deref()
            .is_none_or(str::is_empty)
        && node.resource_id.as_deref().is_none_or(str::is_empty)
        && !flagged(node.clickable)
        && !flagged(node.long_clickable)
        && !flagged(node.scrollable)
        && !flagged(node.checkable)
        && !flagged(node.editable)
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
    fn controls_are_one_line_each_and_unseen_or_plain_nodes_are_only_counted() {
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
        let mut container = node([0, 0, 1080, 2400]);
        container.class_name = Some("android.widget.FrameLayout".to_owned());
        let mut collapsed = node([0, 2400, 1080, 2400]);
        collapsed.text = Some("滚出屏幕的卡片".to_owned());
        let mut hidden = node([0, 0, 0, 0]);
        hidden.text = Some("隐藏分类".to_owned());
        let result: VisualObserveResult = serde_json::from_value(serde_json::json!({
            "observation_id": UuidV4::parse("00000000-0000-4000-8000-000000000001".to_owned())
                .unwrap(),
            "observed_at": "2026-12-14T00:00:00.000Z",
            "display": {"width": 1080, "height": 2400, "rotation": 0},
            "interact": {"coordinate": true, "node_unavailable_reason": "NODE_TARGETS_UNSUPPORTED", "ttl_ms": 30000},
            "foreground": {"package": "com.example", "activity": ".Main"},
            "image_unavailable_reason": "NOT_REQUESTED",
            "nodes": [button, label, container, collapsed, hidden],
        }))
        .unwrap();
        assert_eq!(
            observation_text(&result),
            "observation_id: 00000000-0000-4000-8000-000000000001\n\
             foreground: com.example/.Main\n\
             display: 1080x2400, rotation 0\n\
             interact: coordinate targets; node targets unavailable (NODE_TARGETS_UNSUPPORTED); valid 30000 ms\n\
             image unavailable: NOT_REQUESTED\n\
             nodes: 2 listed; 2 without a visible area not listed; 1 layout containers without text, id or action not listed\n\
             n4 Button \"确定\\n继续\" id=confirm [0,100,200,180] clickable disabled\n\
             TextView desc=\"标题\" id=android:id/title [0,0,1080,90]\n"
        );
    }
}
