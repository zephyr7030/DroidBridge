//! Reads what a scrolling page tells, screen by screen. Two screens are joined by where the texts
//! they share stand, so a text that changed, a header that stays in place and rows that read alike
//! do not repeat or hide anything.

use super::{
    ClearMainScreen, INPUT_SETTLE, LABEL_ABSENT, LABEL_ADVICE, LABEL_AMBIGUOUS, LABEL_PATIENCE,
    LABEL_UNSURE, LabelApp, SEQUENCE_BUDGET, SEQUENCE_OVER, STEP_RETRY, SecondScreenPlace,
    VISUAL_MAX_NODES, VisualExecutionEnvelope, VisualHierarchySnapshot, VisualInteractionRequest,
    VisualObservationCache, VisualPrimitivePort, VisualTarget, executor_is_current,
    expected_package, internal_visual_lock, interruption_advice, labelled_point, main_scene,
    new_uuid, second_screen, source_is_current, verified_failure, verify_foreground_package,
    visible,
};
use crate::ScreenInput;
use crate::{
    AdmittedExecution, CapabilityPort, CapabilitySnapshot, ExecutionFailure, LocalExecutionClaim,
    next_step::AdvisedReason,
};
use contract::{
    ErrorCode, NodeBounds, ReadDirection, ReadListEnd, UuidV4, VisualLabelStep, VisualNode,
    VisualReadListInput, VisualReadListResult,
};
use domain::{DomainError, VisualRoute};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const NOTHING_TO_READ: &str = "nothing on this page both scrolls and tells its text; swipe and take screenshots with visual observe instead";
const LIST_GONE: &str = "no list was found on the screen any more, for example because a dialog opened; observe to see what is there";
const OTHER_APP: &str = "another app is in front of the one to read";
pub(super) const NOTHING_SCROLLS: AdvisedReason = AdvisedReason {
    reason: "no control on the screen has exactly this text or description, and nothing on it scrolls",
    guidance: LABEL_ADVICE,
};
pub(super) const PAGE_ENDS: AdvisedReason = AdvisedReason {
    reason: "the page ends without a control that has exactly this text or description; it may be on another page, or further the other way",
    guidance: LABEL_ADVICE,
};
/// Slow enough that the page hardly runs on, so two screens share about half of their texts.
const SWIPE_MS: u64 = 600;
/// A page that loads more at its end shows it a moment later.
const END_PATIENCE: Duration = Duration::from_millis(1_000);
const TEXT_LIMIT_BYTES: usize = 65_536;
/// How far apart two edges may be that are meant to be the same.
const TOLERANCE: i32 = 3;

struct Line {
    text: String,
    bounds: NodeBounds,
}

/// The texts read so far. A line's bounds are where it would stand if the page were laid out
/// whole, with the first screen in its own place.
struct ListText {
    direction: ReadDirection,
    lines: Vec<Line>,
    /// The last screen as it was shown, and the area that scrolled.
    last: Vec<Line>,
    area: NodeBounds,
    /// What turns a place on the last screen into one on the whole page.
    offset: i32,
    pages: u32,
    unjoined_pages: Vec<u32>,
}

impl ListText {
    fn new(direction: ReadDirection) -> Self {
        Self {
            direction,
            lines: Vec::new(),
            last: Vec::new(),
            area: NodeBounds {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            offset: 0,
            pages: 0,
            unjoined_pages: Vec::new(),
        }
    }

    /// Adds what one screen shows and answers whether the page went on since the one before.
    fn add(&mut self, area: NodeBounds, nodes: &[VisualNode]) -> bool {
        let shown = lines_in(&area, nodes);
        let shift = if self.pages == 0 {
            Some(0)
        } else {
            self.shift(&area, &shown)
        };
        let moved = shift != Some(0);
        let joined = shift.is_some();
        self.offset += shift.unwrap_or_else(|| {
            let height = self.area.bottom - self.area.top;
            match self.direction {
                ReadDirection::Down => height,
                ReadDirection::Up => -height,
            }
        });
        let mut fresh = Vec::new();
        for line in &shown {
            let place = moved_by(&line.bounds, self.offset);
            let known = self.lines.iter_mut().find(|known| {
                (known.text == line.text && overlap(&known.bounds, &place))
                    || same_place(&known.bounds, &place)
            });
            if let Some(known) = known {
                // Now more of it may be shown than when the area cut it off.
                known.bounds.top = known.bounds.top.min(place.top);
                known.bounds.bottom = known.bounds.bottom.max(place.bottom);
                continue;
            }
            // On a page that moved, a row may come to stand where one that reads alike stood.
            let stays = self
                .last
                .iter()
                .any(|last| last.text == line.text && same_place(&last.bounds, &line.bounds))
                && (!moved
                    || only(&self.last, &line.text).is_some()
                        && only(&shown, &line.text).is_some());
            if !stays {
                fresh.push(Line {
                    text: line.text.clone(),
                    bounds: place,
                });
            }
        }
        let went_on = !fresh.is_empty();
        if went_on || moved {
            self.pages += 1;
            if !joined {
                self.unjoined_pages.push(self.pages);
            }
        }
        match self.direction {
            ReadDirection::Down => self.lines.extend(fresh),
            ReadDirection::Up => {
                self.lines.splice(0..0, fresh);
            }
        }
        self.last = shown;
        self.area = area;
        went_on || moved
    }

    /// How far the page went up between the last screen and this one, or none when they share
    /// nothing. Only a text that stands on each once tells it: rows that read alike fit many
    /// distances.
    fn shift(&self, area: &NodeBounds, shown: &[Line]) -> Option<i32> {
        let unmoved = shown.len() == self.last.len()
            && shown
                .iter()
                .zip(&self.last)
                .all(|(now, last)| now.text == last.text && now.bounds == last.bounds);
        if unmoved {
            return Some(0);
        }
        let votes: Vec<i32> = shown
            .iter()
            .filter_map(|now| {
                let before = only(&self.last, &now.text)?;
                only(shown, &now.text)?;
                distance(&self.area, &before.bounds, area, &now.bounds)
            })
            .collect();
        let supporters = |shift: i32| {
            votes
                .iter()
                .filter(|vote| (*vote - shift).abs() <= TOLERANCE)
                .count()
        };
        let moved = votes
            .iter()
            .copied()
            .filter(|shift| shift.abs() > TOLERANCE)
            .max_by_key(|shift| supporters(*shift));
        // A header that stays in place does not tell that the page stayed when no more texts stayed
        // than gave way to other ones.
        let replaced = shown
            .iter()
            .filter(|now| {
                self.last.iter().all(|last| last.text != now.text)
                    && self
                        .last
                        .iter()
                        .any(|last| overlap(&last.bounds, &now.bounds))
            })
            .count();
        let stayed = supporters(0) > replaced;
        // Headers that stay in place may outnumber the few texts two screens share. On a page that
        // did not move, nothing but a single stray text has moved.
        match moved {
            Some(shift)
                if !stayed || supporters(shift) >= 2 || supporters(shift) >= supporters(0) =>
            {
                Some(shift)
            }
            _ => stayed.then_some(0),
        }
    }

    fn bytes(&self) -> usize {
        self.lines.iter().map(|line| line.text.len()).sum()
    }
}

/// The texts of one screen in reading order, each once: a button and the text on it are one.
fn lines_in(area: &NodeBounds, nodes: &[VisualNode]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for node in nodes {
        let text = [&node.text, &node.content_description]
            .into_iter()
            .flatten()
            .map(|text| text.trim())
            .find(|text| !text.is_empty());
        let Some(text) = text else {
            continue;
        };
        let bounds = &node.bounds;
        let within = |from: i32, to: i32, low: i32, high: i32| {
            from < to && (low..high).contains(&(from + (to - from) / 2))
        };
        if within(bounds.left, bounds.right, area.left, area.right)
            && within(bounds.top, bounds.bottom, area.top, area.bottom)
            && !lines
                .iter()
                .any(|line| line.text == text && overlap(&line.bounds, bounds))
        {
            lines.push(Line {
                text: text.to_owned(),
                bounds: bounds.clone(),
            });
        }
    }
    lines
}

/// The line that reads `text`, when no other one does.
fn only<'a>(lines: &'a [Line], text: &str) -> Option<&'a Line> {
    let mut alike = lines.iter().filter(|line| line.text == text);
    alike.next().filter(|_| alike.next().is_none())
}

/// How far one text went up, told by an edge that the area cut off on neither screen.
fn distance(
    area_before: &NodeBounds,
    before: &NodeBounds,
    area: &NodeBounds,
    now: &NodeBounds,
) -> Option<i32> {
    if before.top > area_before.top && now.top > area.top {
        Some(before.top - now.top)
    } else if before.bottom < area_before.bottom && now.bottom < area.bottom {
        Some(before.bottom - now.bottom)
    } else {
        None
    }
}

fn moved_by(bounds: &NodeBounds, offset: i32) -> NodeBounds {
    NodeBounds {
        top: bounds.top + offset,
        bottom: bounds.bottom + offset,
        ..bounds.clone()
    }
}

fn overlap(a: &NodeBounds, b: &NodeBounds) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn same_place(a: &NodeBounds, b: &NodeBounds) -> bool {
    [
        (a.left, b.left),
        (a.top, b.top),
        (a.right, b.right),
        (a.bottom, b.bottom),
    ]
    .iter()
    .all(|(a, b)| (a - b).abs() <= TOLERANCE)
}

/// The part of the display that scrolls: the largest one, or the smallest within it that still
/// takes more than half of that. Pagers and pull-to-refresh frames scroll as well and hold the
/// list together with the bars around it.
fn scrolling_area(scene: &VisualHierarchySnapshot) -> Option<NodeBounds> {
    let display = &scene.display.display;
    let size =
        |area: &NodeBounds| i64::from(area.right - area.left) * i64::from(area.bottom - area.top);
    let areas: Vec<_> = scene
        .nodes
        .iter()
        .filter(|node| {
            node.scrollable == Some(true) && visible(&node.bounds, display.width, display.height)
        })
        .map(|node| NodeBounds {
            left: node.bounds.left.max(0),
            top: node.bounds.top.max(0),
            right: node.bounds.right.min(display.width.cast_signed()),
            bottom: node.bounds.bottom.min(display.height.cast_signed()),
        })
        .collect();
    let largest = areas.iter().max_by_key(|area| size(area))?;
    areas
        .iter()
        .filter(|area| overlap(area, largest) && size(area) * 2 > size(largest))
        .min_by_key(|area| size(area))
        .cloned()
}

/// Where a swipe starts and ends that moves the area by half its height.
fn swipe(area: &NodeBounds, direction: ReadDirection) -> (u32, u32, u32) {
    let at = |value: i32| u32::try_from(value).unwrap_or(0);
    let quarter = (area.bottom - area.top) / 4;
    let (low, high) = (at(area.bottom - quarter), at(area.top + quarter));
    let x = at(area.left + (area.right - area.left) / 2);
    match direction {
        ReadDirection::Down => (x, low, high),
        ReadDirection::Up => (x, high, low),
    }
}

struct Reading<'a, C, P> {
    capabilities: &'a C,
    primitives: &'a P,
    observations: &'a Arc<Mutex<VisualObservationCache>>,
    execution: &'a AdmittedExecution,
    claim: &'a LocalExecutionClaim,
    envelope: &'a VisualExecutionEnvelope,
    /// Its own, so what the agent's observation can address stays as it was.
    observation_id: UuidV4,
    direction: ReadDirection,
    lease_id: Option<&'a UuidV4>,
    package: String,
    /// The app to read on the second screen, in the use of it that the caller saw.
    opening: Option<second_screen::SecondScreenOpening>,
    started: Instant,
    text: ListText,
    /// The last swipe brought nothing new.
    at_end: bool,
}

/// Reads and scrolls until the page ends or a limit is reached. Once something was read, what
/// stops it is told beside the text; only the user's stop and an unclean end fail the call.
pub(super) async fn execute<C: CapabilityPort, P: VisualPrimitivePort>(
    capabilities: &C,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualReadListInput,
) -> Result<serde_json::Value, ExecutionFailure> {
    let package = expected_package(
        observations,
        envelope.admitted_at_ms,
        Some(&input.observation_id),
        envelope.second_screen,
    )?;
    let mut reading = Reading {
        capabilities,
        primitives,
        observations,
        execution,
        claim,
        envelope,
        observation_id: new_uuid().map_err(verified_failure)?,
        direction: input.direction,
        lease_id: input.lease_id.as_ref(),
        package: package.unwrap_or_default(),
        opening: envelope
            .second_screen
            .then(|| {
                second_screen::seen_opening(
                    observations,
                    envelope.admitted_at_ms,
                    super::TouchPlace::Observation(&input.observation_id),
                )
            })
            .transpose()?,
        started: Instant::now(),
        text: ListText::new(input.direction),
        at_end: false,
    };
    let (ended, reason) = loop {
        match reading.turn(input.max_pages) {
            Ok(Some(ended)) => break (ended, None),
            Ok(None) => {}
            Err(failure)
                if reading.text.lines.is_empty()
                    || !failure.cleanup_verified
                    || failure.error.reason == crate::user_stop::STOPPED =>
            {
                return Err(failure);
            }
            Err(failure) => {
                claim.checkpoint().map_err(verified_failure)?;
                let reason =
                    interruption_advice(failure.error.reason).unwrap_or(failure.error.reason);
                break (ReadListEnd::Interrupted, Some(reason.to_owned()));
            }
        }
        tokio::time::sleep(if reading.at_end {
            END_PATIENCE
        } else {
            INPUT_SETTLE
        })
        .await;
    };
    let text = reading.text;
    serde_json::to_value(VisualReadListResult {
        lines: text.lines.into_iter().map(|line| line.text).collect(),
        pages: text.pages,
        ended,
        reason,
        unjoined_pages: text.unjoined_pages,
    })
    .map_err(|_| {
        verified_failure(DomainError::new(
            ErrorCode::InternalError,
            "visual read_list encoding failed",
        ))
    })
}

pub(super) struct LabelSearch<'a> {
    pub(super) step: &'a VisualLabelStep,
    pub(super) meant_for: &'a LabelApp,
    pub(super) route: VisualRoute,
    pub(super) lease_id: Option<&'a UuidV4>,
    /// When the sequence began.
    pub(super) started: Instant,
}

/// Scrolls the page until the control that a label names is on the screen.
pub(super) async fn scroll_to<C: CapabilityPort, P: VisualPrimitivePort>(
    capabilities: &C,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    search: LabelSearch<'_>,
) -> Result<serde_json::Value, ExecutionFailure> {
    let direction = search.step.direction.unwrap_or_default();
    let mut reading = Reading {
        capabilities,
        primitives,
        observations,
        execution,
        claim,
        envelope,
        observation_id: new_uuid().map_err(verified_failure)?,
        direction,
        lease_id: search.lease_id,
        package: match search.meant_for {
            LabelApp::Main(package) => package.clone(),
            LabelApp::Second(_) => String::new(),
        },
        opening: match search.meant_for {
            LabelApp::Main(_) => None,
            LabelApp::Second(opening) => Some(*opening),
        },
        started: search.started,
        text: ListText::new(direction),
        at_end: false,
    };
    let arrived = Instant::now();
    let failed = |code, reason| Err(verified_failure(DomainError::new(code, reason)));
    loop {
        claim.checkpoint().map_err(verified_failure)?;
        let current = capabilities.current().map_err(verified_failure)?;
        if !source_is_current(&current, &execution.executor, search.route) {
            return failed(
                ErrorCode::StaleAuthority,
                "visual executor changed between two steps",
            );
        }
        let (scene, second) = reading.scene(&current)?;
        if let LabelApp::Main(package) = search.meant_for {
            verify_foreground_package(&scene, package).map_err(verified_failure)?;
        }
        match labelled_point(&scene, None, &search.step.label) {
            Err(error) if error.reason == LABEL_ABSENT.reason => {}
            // It is there; which of several is meant shows once one of them is used.
            Ok(_) => return Ok(serde_json::json!({})),
            Err(error) if [LABEL_AMBIGUOUS, LABEL_UNSURE].contains(&error.reason) => {
                return Ok(serde_json::json!({}));
            }
            Err(error) => return Err(verified_failure(error)),
        }
        if search.started.elapsed() >= SEQUENCE_BUDGET {
            return failed(ErrorCode::Timeout, SEQUENCE_OVER);
        }
        let Some(area) = scrolling_area(&scene) else {
            if arrived.elapsed() < LABEL_PATIENCE {
                tokio::time::sleep(STEP_RETRY).await;
                continue;
            }
            return failed(ErrorCode::NotFound, NOTHING_SCROLLS.reason);
        };
        let went_on = reading.text.add(area.clone(), &scene.nodes);
        if !went_on && reading.at_end {
            return failed(ErrorCode::NotFound, PAGE_ENDS.reason);
        }
        reading.at_end = !went_on;
        reading.scroll(scene, second, &area)?;
        tokio::time::sleep(if reading.at_end {
            END_PATIENCE
        } else {
            INPUT_SETTLE
        })
        .await;
    }
}

impl<C: CapabilityPort, P: VisualPrimitivePort> Reading<'_, C, P> {
    /// What the page shows now and, on the second screen, whose it is.
    fn scene(
        &self,
        current: &CapabilitySnapshot,
    ) -> Result<(VisualHierarchySnapshot, Option<SecondScreenPlace>), ExecutionFailure> {
        if self.envelope.second_screen {
            let (scene, place) = second_screen::scene(
                self.primitives,
                self.execution,
                self.claim,
                VISUAL_MAX_NODES,
            )?;
            if self.opening != Some(place.opening()) {
                return Err(second_screen::other_app());
            }
            second_screen::agent_has_the_app(self.observations, self.envelope.admitted_at_ms)?;
            return Ok((scene, Some(place)));
        }
        let scene = main_scene(
            self.primitives,
            self.execution,
            self.claim,
            current,
            self.envelope,
            &self.observation_id,
        )?;
        Ok((scene, None))
    }

    /// Reads one screen and, unless reading ends there, goes on to the next.
    fn turn(&mut self, max_pages: u32) -> Result<Option<ReadListEnd>, ExecutionFailure> {
        self.claim.checkpoint().map_err(verified_failure)?;
        let current = self.capabilities.current().map_err(verified_failure)?;
        if !executor_is_current(&current, self.execution, self.envelope.route()) {
            return Err(verified_failure(DomainError::new(
                ErrorCode::StaleAuthority,
                "visual executor changed while reading",
            )));
        }
        let (scene, second) = self.scene(&current)?;
        verify_foreground_package(&scene, &self.package).map_err(|_| {
            verified_failure(DomainError::new(ErrorCode::StaleReference, OTHER_APP))
        })?;
        let reason = if self.text.pages == 0 {
            NOTHING_TO_READ
        } else {
            LIST_GONE
        };
        let unreadable = || verified_failure(DomainError::new(ErrorCode::NotFound, reason));
        let area = scrolling_area(&scene).ok_or_else(unreadable)?;
        let went_on = self.text.add(area.clone(), &scene.nodes);
        if self.text.lines.is_empty() {
            return Err(unreadable());
        }
        if !went_on && self.at_end {
            return Ok(Some(ReadListEnd::End));
        }
        self.at_end = !went_on;
        if self.text.pages >= max_pages {
            return Ok(Some(ReadListEnd::PageLimit));
        }
        if self.text.bytes() >= TEXT_LIMIT_BYTES {
            return Ok(Some(ReadListEnd::SizeLimit));
        }
        if self.started.elapsed() >= SEQUENCE_BUDGET {
            return Ok(Some(ReadListEnd::TimeLimit));
        }
        self.scroll(scene, second, &area)?;
        Ok(None)
    }

    fn scroll(
        &self,
        scene: VisualHierarchySnapshot,
        second: Option<SecondScreenPlace>,
        area: &NodeBounds,
    ) -> Result<(), ExecutionFailure> {
        let now_ms = self
            .envelope
            .admitted_at_ms
            .saturating_add(self.started.elapsed().as_millis() as u64);
        self.observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .admit_interaction(self.lease_id, now_ms)
            .map_err(verified_failure)?;
        let (x, from_y, to_y) = swipe(area, self.direction);
        if let Some(place) = second {
            second_screen::swipe(
                self.primitives,
                self.execution,
                self.claim,
                place,
                (x, from_y, to_y),
                SWIPE_MS,
            )?;
        } else {
            let clear = ClearMainScreen::new(self.primitives, self.observations)?;
            self.primitives.interact(
                self.execution,
                VisualInteractionRequest::Coordinate {
                    observation_id: self.observation_id.clone(),
                    input: ScreenInput::Swipe {
                        from_x: x,
                        from_y,
                        to_x: x,
                        to_y,
                        duration_ms: SWIPE_MS,
                    },
                    display: scene.display,
                    proof: scene.proof,
                    target: Some(VisualTarget {
                        max_nodes: VISUAL_MAX_NODES,
                        package: Some(self.package.clone()),
                        node: None,
                    }),
                },
                self.claim,
            )?;
            drop(clear);
        }
        self.observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .last_input_at = Some(Instant::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: NodeBounds = NodeBounds {
        left: 0,
        top: 200,
        right: 1000,
        bottom: 1200,
    };

    /// What the area shows of rows of 100 px, each a name and a button, when scrolled by `top`.
    fn screen(rows: std::ops::Range<i32>, top: i32) -> Vec<VisualNode> {
        let mut nodes = vec![node("Header", 0, 200, 250)];
        for row in rows {
            let from = AREA.top + row * 100 - top;
            nodes.push(node(&format!("Row {row}"), 0, from + 10, from + 50));
            nodes.push(node("Like", 500, from + 50, from + 90));
        }
        nodes.into_iter().filter_map(cut).collect()
    }

    /// The part of a node that lies in the area.
    fn cut(mut node: VisualNode) -> Option<VisualNode> {
        node.bounds.top = node.bounds.top.max(AREA.top);
        node.bounds.bottom = node.bounds.bottom.min(AREA.bottom);
        (node.bounds.top < node.bounds.bottom).then_some(node)
    }

    fn node(text: &str, left: i32, top: i32, bottom: i32) -> VisualNode {
        serde_json::from_value(serde_json::json!({
            "text": text,
            "bounds": {"left": left, "top": top, "right": left + 400, "bottom": bottom}
        }))
        .unwrap()
    }

    fn rows(lines: &[Line]) -> Vec<i32> {
        lines
            .iter()
            .filter_map(|line| line.text.strip_prefix("Row "))
            .map(|row| row.parse().unwrap())
            .collect()
    }

    #[test]
    fn screens_join_into_each_row_once() {
        let mut text = ListText::new(ReadDirection::Down);
        for top in [0, 470, 1003, 1460, 1500] {
            assert!(text.add(AREA, &screen(0..25, top)));
        }
        assert!(!text.add(AREA, &screen(0..25, 1500)));
        assert_eq!(rows(&text.lines), (0..25).collect::<Vec<_>>());
        let count = |wanted: &str| text.lines.iter().filter(|line| line.text == wanted).count();
        assert_eq!((count("Like"), count("Header")), (25, 1));
        assert_eq!((text.pages, text.unjoined_pages.len()), (5, 0));
    }

    #[test]
    fn reading_back_puts_earlier_rows_first() {
        let mut text = ListText::new(ReadDirection::Up);
        for top in [1500, 990, 480, 0] {
            assert!(text.add(AREA, &screen(0..25, top)));
        }
        assert!(!text.add(AREA, &screen(0..25, 0)));
        assert_eq!(rows(&text.lines), (0..25).collect::<Vec<_>>());
    }

    #[test]
    fn a_page_that_shares_nothing_is_named_and_a_changed_text_is_not_new() {
        let mut text = ListText::new(ReadDirection::Down);
        let without_header = |rows, top| screen(rows, top)[1..].to_vec();
        text.add(AREA, &without_header(0..10, 0));
        text.add(AREA, &without_header(20..30, 2000));
        assert_eq!(text.unjoined_pages, [2]);
        assert_eq!(rows(&text.lines).len(), 20);

        // Neither does a header that stays hide that every row below it is another one.
        for first in [10, 20] {
            let mut text = ListText::new(ReadDirection::Down);
            text.add(AREA, &screen(0..10, 0));
            assert!(text.add(AREA, &screen(first..first + 10, first * 100)));
            assert_eq!(text.unjoined_pages, [2]);
            assert_eq!(rows(&text.lines).len(), 20);
            let headers = text.lines.iter().filter(|line| line.text == "Header");
            assert_eq!(headers.count(), 1);
            assert!(!text.add(AREA, &screen(first..first + 10, first * 100)));
        }

        // One text that fills the page below the header is another one after a swipe.
        let mut filled = ListText::new(ReadDirection::Down);
        for name in ["First", "Second"] {
            let page = [node("Header", 0, 200, 250), node(name, 0, 250, 1200)];
            assert!(filled.add(AREA, &page));
            assert!(!filled.add(AREA, &page));
        }
        let read: Vec<_> = filled.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(read, ["Header", "First", "Second"]);

        let mut changed = without_header(20..30, 2000);
        changed[0].text = Some("Row 20, seen".to_owned());
        assert!(!text.add(AREA, &changed));
        assert_eq!(text.lines.len(), 40);

        // A long text is one, whichever part of it a screen shows.
        let mut text = ListText::new(ReadDirection::Down);
        for top in [0, 600, 1200, 1600] {
            let mut nodes = screen(0..30, top);
            nodes.push(cut(node("Long", 500, 1150 - top, 1850 - top)).unwrap());
            assert!(text.add(AREA, &nodes));
        }
        let long = text.lines.iter().filter(|line| line.text == "Long");
        assert_eq!(long.count(), 1);

        // More was loaded below without the page moving.
        let mut text = ListText::new(ReadDirection::Down);
        text.add(AREA, &screen(0..5, 0));
        assert!(text.add(AREA, &screen(0..8, 0)));
        assert_eq!(rows(&text.lines), (0..8).collect::<Vec<_>>());
    }
}
