//! ScreenAnnotationManager and the bounds in shared-utils/SpaceState/SpaceState.ts.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Ctx, SpaceState};

const MAX_ELEMENTS: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenAnnotationPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenAnnotationElement {
    pub id: String,
    pub tool: String,
    pub color: String,
    pub width: f32,
    pub points: Vec<ScreenAnnotationPoint>,
}

impl ScreenAnnotationElement {
    fn valid(&self) -> bool {
        (1..=200).contains(&self.id.encode_utf16().count())
            && matches!(self.tool.as_str(), "pen" | "line" | "arrow" | "rect")
            && (1..=32).contains(&self.color.encode_utf16().count())
            && self.width > 0.0
            // JSON patches widen protobuf floats to the browser's double precision.
            && f64::from(self.width) <= 0.05
            && (1..=5000).contains(&self.points.len())
            && self.points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAnnotation {
    #[serde(flatten)]
    pub element: ScreenAnnotationElement,
    pub author_user_id: String,
    pub at: i64,
    /// Break timestamp ties in insertion order, as a stable sort of Object.keys does.
    #[serde(skip)]
    order: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenAnnotation {
    pub others_allowed: bool,
    pub elements: BTreeMap<String, StoredAnnotation>,
}

impl ScreenAnnotation {
    pub(super) fn remove(&mut self, sender: &str, target: &str, id: &str) -> Result<(), String> {
        if sender != target && self.elements.get(id).is_some_and(|e| e.author_user_id != sender) {
            return Err("Only the author or the user sharing the screen can erase an annotation".into());
        }
        self.elements.remove(id);
        Ok(())
    }
}

pub(super) fn upsert(
    state: &mut SpaceState,
    ctx: &Ctx<'_>,
    target: String,
    element: ScreenAnnotationElement,
) -> Result<(), String> {
    if !ctx.members.iter().any(|m| m.space_user_id == target && m.screen_sharing_state) {
        return Err(format!("User {target} is not sharing their screen"));
    }
    let sender = &ctx.sender.space_user_id;
    let screen = state.annotations.entry(target.clone()).or_default();
    if sender != &target && !screen.others_allowed {
        return Err("Annotations on this screen share are reserved to the user sharing it".into());
    }
    let previous = screen.elements.get(&element.id);
    if previous.is_some_and(|e| e.author_user_id != *sender) {
        return Err("Only the author of an annotation can change it".into());
    }
    if sender.is_empty() || !element.valid() {
        return Err("Invalid screen annotation element".into());
    }
    let (at, order) = match previous {
        Some(e) => (e.at, e.order),
        None => (ctx.now, screen.elements.values().map(|e| e.order).max().unwrap_or(0) + 1),
    };
    screen.elements.insert(element.id.clone(), StoredAnnotation { element, author_user_id: sender.clone(), at, order });
    if screen.elements.len() > MAX_ELEMENTS
        && let Some((oldest, _)) = screen.elements.iter().min_by_key(|(_, e)| (e.at, e.order))
    {
        screen.elements.remove(&oldest.clone());
    }
    Ok(())
}
