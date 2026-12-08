use crate::drag::point_segment_distance;
use crate::Segment as InteractiveRouteSegment;
use core_rs::BoardTrace;

/// Remove only terminal retraces contained in the newly generated middle.
/// Both retained chains end at the same exact vertex; existing copper is untouched.
pub(super) fn trim_middle_retrace(
    middle: &mut BoardTrace,
    segments: &mut Vec<InteractiveRouteSegment>,
) -> bool {
    let mut changed = false;
    while let Some(last) = segments.last() {
        let at_start = (last.x2 - middle.x1).hypot(last.y2 - middle.y1) < 1e-7;
        let at_end = (last.x2 - middle.x2).hypot(last.y2 - middle.y2) < 1e-7;
        if (!at_start && !at_end) || point_segment_distance(last.x1, last.y1, middle) > 1e-7 {
            break;
        }
        let (opposite_x, opposite_y) = if at_start {
            (middle.x2, middle.y2)
        } else {
            (middle.x1, middle.y1)
        };
        if (last.x1 - opposite_x).hypot(last.y1 - opposite_y) < 1e-6 {
            break;
        }
        if at_start {
            middle.x1 = last.x1;
            middle.y1 = last.y1;
        } else {
            middle.x2 = last.x1;
            middle.y2 = last.y1;
        }
        segments.pop();
        changed = true;
    }
    changed
}
