//! Input as the device injects it into a screen, and the check that comes before it on the main one.

use crate::{
    ExecutionFailure, LocalExecutionClaim, STALE_DISPLAY, STALE_TARGET, VisualDisplaySnapshot,
    VisualHierarchySnapshot, VisualInteractionRequest, next_step::AdvisedReason, validate_point,
    verify_coordinate_scene, verify_foreground_package, visual_stale,
};
use contract::{DisplayGeometry, ErrorCode, PointTarget, UuidV4, VisualInteractInput};
use domain::DomainError;
use serde::Serialize;

const TEXT_LIMIT_BYTES: usize = 8_192;

/// What `ScreenInput` in `:ui-common` performs, on the main and on the second screen alike.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ScreenInput {
    Tap {
        x: u32,
        y: u32,
    },
    LongPress {
        x: u32,
        y: u32,
    },
    MultiTap {
        x: u32,
        y: u32,
        count: u32,
    },
    Swipe {
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        duration_ms: u64,
    },
    /// A press that is held until the item is picked up, then moved.
    Drag {
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        duration_ms: u64,
    },
    /// Two fingers on opposite sides of a centre, each `radius` pixels away from it.
    TwoFingers {
        x: u32,
        y: u32,
        from_radius: u32,
        to_radius: u32,
        degrees: i32,
        duration_ms: u64,
    },
    /// The modifier keys that `meta_state` names are held while the key is pressed.
    Key {
        key_code: i32,
        meta_state: i32,
    },
    /// Key presses for whatever has input focus; only for text that [`keyboard_types`].
    Type {
        text: String,
    },
}

impl ScreenInput {
    /// The point whose control must still be the observed one. Gestures over an area aim at none.
    pub fn aim(&self) -> Option<(u32, u32)> {
        match *self {
            Self::Tap { x, y } | Self::LongPress { x, y } | Self::MultiTap { x, y, .. } => {
                Some((x, y))
            }
            Self::Drag { from_x, from_y, .. } => Some((from_x, from_y)),
            Self::Swipe { .. } | Self::TwoFingers { .. } | Self::Key { .. } | Self::Type { .. } => {
                None
            }
        }
    }

    /// What `input` does with fingers on `display`. `node` is the point that a target named by its
    /// node stands for.
    pub(crate) fn touch(
        input: &VisualInteractInput,
        display: &DisplayGeometry,
        node: Option<(u32, u32)>,
    ) -> Result<Self, DomainError> {
        let on_display = |x: u32, y: u32| validate_point(display, x, y).map(|()| (x, y));
        let point = |target: &PointTarget| match (target, node) {
            (PointTarget::Coordinate { x, y, .. }, _) => on_display(*x, *y),
            (PointTarget::Node { .. }, Some((x, y))) => on_display(x, y),
            (PointTarget::Node { .. }, None) => Err(visual_stale(STALE_TARGET)),
        };
        Ok(match input {
            VisualInteractInput::Tap { target, .. } => {
                let (x, y) = point(target)?;
                Self::Tap { x, y }
            }
            VisualInteractInput::LongPress { target, .. } => {
                let (x, y) = point(target)?;
                Self::LongPress { x, y }
            }
            VisualInteractInput::MultiTap { target, count, .. } => {
                let (x, y) = point(target)?;
                Self::MultiTap {
                    x,
                    y,
                    count: *count,
                }
            }
            VisualInteractInput::Swipe {
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                ..
            } => {
                let (from_x, from_y) = on_display(*from_x, *from_y)?;
                let (to_x, to_y) = on_display(*to_x, *to_y)?;
                Self::Swipe {
                    from_x,
                    from_y,
                    to_x,
                    to_y,
                    duration_ms: *duration_ms,
                }
            }
            VisualInteractInput::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                ..
            } => {
                let (from_x, from_y) = on_display(*from_x, *from_y)?;
                let (to_x, to_y) = on_display(*to_x, *to_y)?;
                Self::Drag {
                    from_x,
                    from_y,
                    to_x,
                    to_y,
                    duration_ms: *duration_ms,
                }
            }
            VisualInteractInput::Pinch {
                x,
                y,
                scale,
                duration_ms,
                ..
            } => {
                let (x, y) = on_display(*x, *y)?;
                let wide = finger_radius(display, x, y)?;
                let narrow = |ratio: f64| (f64::from(wide) * ratio).round() as u32;
                let (from_radius, to_radius) = if *scale > 1.0 {
                    (narrow(1.0 / scale), wide)
                } else {
                    (wide, narrow(*scale))
                };
                Self::TwoFingers {
                    x,
                    y,
                    from_radius,
                    to_radius,
                    degrees: 0,
                    duration_ms: *duration_ms,
                }
            }
            VisualInteractInput::Rotate {
                x,
                y,
                degrees,
                duration_ms,
                ..
            } => {
                let (x, y) = on_display(*x, *y)?;
                let radius = finger_radius(display, x, y)?;
                Self::TwoFingers {
                    x,
                    y,
                    from_radius: radius,
                    to_radius: radius,
                    degrees: *degrees,
                    duration_ms: *duration_ms,
                }
            }
            VisualInteractInput::Text { .. } | VisualInteractInput::Key { .. } => {
                return Err(DomainError::new(
                    ErrorCode::InternalError,
                    "focused input is no touch",
                ));
            }
        })
    }
}

/// How far from the centre two fingers stay when they are furthest apart: wide enough for Android
/// to see two fingers when they are close as well, and always on the display.
fn finger_radius(display: &DisplayGeometry, x: u32, y: u32) -> Result<u32, DomainError> {
    let shorter = display.width.min(display.height);
    let room = x
        .min(display.width - 1 - x)
        .min(y)
        .min(display.height - 1 - y);
    if room < shorter / 8 {
        return Err(DomainError::invalid(
            "the centre is too close to the edge of the screen for two fingers",
        ));
    }
    Ok(room.min(shorter * 2 / 5))
}

/// What a touch names the place it is meant for by; none for input that goes to the focused editor.
pub(crate) enum TouchPlace<'a> {
    Node(&'a str),
    Observation(&'a UuidV4),
}

pub(crate) fn touch_place(input: &VisualInteractInput) -> Option<TouchPlace<'_>> {
    match input {
        VisualInteractInput::Tap { target, .. }
        | VisualInteractInput::LongPress { target, .. }
        | VisualInteractInput::MultiTap { target, .. } => Some(match target {
            PointTarget::Node { node_ref } => TouchPlace::Node(node_ref),
            PointTarget::Coordinate { observation_id, .. } => {
                TouchPlace::Observation(observation_id)
            }
        }),
        VisualInteractInput::Swipe { observation_id, .. }
        | VisualInteractInput::Drag { observation_id, .. }
        | VisualInteractInput::Pinch { observation_id, .. }
        | VisualInteractInput::Rotate { observation_id, .. } => {
            Some(TouchPlace::Observation(observation_id))
        }
        VisualInteractInput::Text { .. } | VisualInteractInput::Key { .. } => None,
    }
}

/// The error reason when a text typed by pasting could not be taken off the clipboard again.
pub const TEXT_LEFT_ON_CLIPBOARD: AdvisedReason = AdvisedReason {
    reason: "the typed text is still on the clipboard",
    guidance: concat!(
        "The text may have been typed, but it is still on the clipboard in place of what was ",
        "there. Observe before you type again, and clear the clipboard with android clipboard."
    ),
};

/// The error reason for a focused editor that text cannot be set in.
pub const EDITOR_REFUSED_TEXT: AdvisedReason = AdvisedReason {
    reason: "the focused editor does not accept this text",
    guidance: concat!(
        "Nothing was typed. Without DroidBridge's accessibility service, a password field takes ",
        "only English letters, digits and symbols."
    ),
};

/// Whether the virtual keyboard has a key for every character: its key character map covers
/// printable ASCII only.
pub fn keyboard_types(text: &str) -> bool {
    text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

/// Checks a main screen request against the display and scene as they are now, which `display` and
/// `scene` (with the number of leading nodes to keep) read, and gives the input to inject.
pub fn checked_input(
    request: VisualInteractionRequest,
    display: impl FnOnce() -> Result<VisualDisplaySnapshot, ExecutionFailure>,
    scene: impl FnOnce(VisualDisplaySnapshot, u32) -> Result<VisualHierarchySnapshot, ExecutionFailure>,
) -> Result<ScreenInput, ExecutionFailure> {
    match request {
        VisualInteractionRequest::Coordinate {
            observation_id: _,
            input,
            display: observed,
            proof,
            target,
        } => {
            if display()? != observed {
                return Err(refused(visual_stale(STALE_DISPLAY)));
            }
            let fresh = scene(
                observed,
                target.as_ref().map_or(1, |target| target.max_nodes),
            )?;
            verify_coordinate_scene(&fresh, &proof, input.aim(), target.as_ref())
                .map_err(refused)?;
            Ok(input)
        }
        VisualInteractionRequest::FocusedText {
            text,
            expected_package,
        } => {
            if text.len() > TEXT_LIMIT_BYTES || text.contains('\0') {
                return Err(unsupported("focused text exceeds the input bound"));
            }
            if let Some(package) = expected_package {
                verify_foreground_package(&scene(display()?, 1)?, &package).map_err(refused)?;
            }
            Ok(ScreenInput::Type { text })
        }
        VisualInteractionRequest::Key {
            key_code,
            meta_state,
            expected_package,
        } => {
            if key_code < 0 {
                return Err(unsupported("key code is invalid"));
            }
            if let Some(package) = expected_package {
                verify_foreground_package(&scene(display()?, 1)?, &package).map_err(refused)?;
            }
            Ok(ScreenInput::Key {
                key_code,
                meta_state,
            })
        }
        VisualInteractionRequest::Node { .. } => Err(refused(DomainError::new(
            ErrorCode::StaleAuthority,
            "privileged XML does not own actionable nodes",
        ))),
    }
}

/// Reads what the device answered to an input on the main screen.
pub fn input_delivered(reply: &[u8], claim: &LocalExecutionClaim) -> Result<(), ExecutionFailure> {
    #[derive(serde::Deserialize)]
    struct Facts {
        refused: Option<String>,
    }
    let facts: Facts = serde_json::from_slice(reply).map_err(|_| {
        refused(DomainError::new(
            ErrorCode::IoError,
            "input reply is invalid",
        ))
    })?;
    let error = match facts.refused.as_deref() {
        None => return Ok(()),
        Some("STOPPED_BY_USER") => claim
            .checkpoint()
            .err()
            .unwrap_or_else(|| DomainError::new(ErrorCode::Cancelled, "execution was cancelled")),
        Some("INPUT_REFUSED") => DomainError::new(
            ErrorCode::ExecutionFailed,
            "main screen did not accept the input",
        ),
        Some("READER_BUSY") => crate::screen_reader_busy(),
        Some("NO_EDITOR" | "NO_APP") => DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "no editor has input focus",
        ),
        Some("NOT_EDITABLE") => {
            DomainError::new(ErrorCode::Unsupported, EDITOR_REFUSED_TEXT.reason)
        }
        Some(_) => DomainError::new(ErrorCode::IoError, "main screen input failed"),
    };
    Err(refused(error))
}

fn unsupported(reason: &'static str) -> ExecutionFailure {
    refused(DomainError::new(ErrorCode::Unsupported, reason))
}

fn refused(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error,
        cleanup_verified: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_printable_ascii_is_typed() {
        assert!(keyboard_types("abcXYZ123 !~ 100%s"));
        for text in [
            "中文测试",
            "，。！？「」",
            "ＡＢＣ１２３",
            "🙂🚀𠮷",
            "abc中文123",
            "tab	here",
        ] {
            assert!(!keyboard_types(text), "{text}");
        }
    }

    #[test]
    fn input_is_delivered_only_when_the_device_refused_nothing() {
        let claim = crate::LocalExecutionClaims::default()
            .claim(UuidV4::parse("11111111-1111-4111-8111-111111111111").unwrap())
            .unwrap();
        assert!(input_delivered(b"{}", &claim).is_ok());
        for (reply, code) in [
            (r#"{"refused":"STOPPED_BY_USER"}"#, ErrorCode::Cancelled),
            (r#"{"refused":"INPUT_REFUSED"}"#, ErrorCode::ExecutionFailed),
            (r#"{"refused":"NOT_EDITABLE"}"#, ErrorCode::Unsupported),
            (
                r#"{"refused":"NO_EDITOR"}"#,
                ErrorCode::CapabilityUnavailable,
            ),
            (
                r#"{"refused":"READER_BUSY"}"#,
                ErrorCode::CapabilityUnavailable,
            ),
            (r#"{"refused":"FAILED"}"#, ErrorCode::IoError),
            ("", ErrorCode::IoError),
        ] {
            let failure = input_delivered(reply.as_bytes(), &claim).unwrap_err();
            assert_eq!(failure.error.code, code, "{reply}");
        }
    }

    #[test]
    fn input_names_its_operation_beside_its_values() {
        assert_eq!(
            serde_json::to_value(ScreenInput::LongPress { x: 3, y: 4 }).unwrap(),
            serde_json::json!({"operation": "long_press", "x": 3, "y": 4}),
        );
    }

    #[test]
    fn two_fingers_stay_on_the_display_and_apart() {
        let display = DisplayGeometry {
            width: 1000,
            height: 2000,
            rotation: 0,
            density_dpi: None,
        };
        let observation_id = UuidV4::parse("11111111-1111-4111-8111-111111111111").unwrap();
        let pinch = |x, scale| {
            ScreenInput::touch(
                &VisualInteractInput::Pinch {
                    observation_id: observation_id.clone(),
                    x,
                    y: 1000,
                    scale,
                    duration_ms: 500,
                    lease_id: None,
                    observe: false,
                },
                &display,
                None,
            )
        };
        let radii = |input| match input {
            Ok(ScreenInput::TwoFingers {
                from_radius,
                to_radius,
                degrees: 0,
                ..
            }) => (from_radius, to_radius),
            other => panic!("{other:?}"),
        };
        assert_eq!(radii(pinch(500, 2.0)), (200, 400));
        assert_eq!(radii(pinch(500, 0.5)), (400, 200));
        assert_eq!(radii(pinch(200, 2.0)), (100, 200));
        assert_eq!(
            pinch(100, 2.0).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        assert!(pinch(1000, 2.0).is_err());
    }

    #[test]
    fn a_key_is_checked_against_the_observed_app_only_when_there_is_one() {
        let key = |key_code, expected_package| VisualInteractionRequest::Key {
            key_code,
            meta_state: 0x1000,
            expected_package,
        };
        let unread = || Err(unsupported("read"));
        assert_eq!(
            checked_input(key(29, None), unread, |_, _| unreachable!()).unwrap(),
            ScreenInput::Key {
                key_code: 29,
                meta_state: 0x1000
            }
        );
        let checked = checked_input(key(29, Some("a.b".into())), unread, |_, _| unreachable!());
        assert_eq!(checked.unwrap_err().error.reason, "read");
        assert!(checked_input(key(-1, None), unread, |_, _| unreachable!()).is_err());
    }
}
