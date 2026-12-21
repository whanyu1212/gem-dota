//! Causal packet histories shared by hero and courier observations.

pub(super) type Changes<T> = Vec<(u32, Option<T>)>;

// Packet ticks are monotone at the tracker boundary. Collapse same-tick
// overwrites, including a change followed by a return to the previous value.
pub(super) fn record<T: PartialEq>(log: &mut Changes<T>, tick: u32, value: Option<T>) {
    if log.last().is_some_and(|(t, _)| *t == tick) {
        log.pop();
    }
    if log.last().and_then(|(_, v)| v.as_ref()) != value.as_ref() {
        log.push((tick, value));
    }
}

pub(super) fn latest<T: Clone>(log: &Changes<T>, tick: u32) -> (u32, Option<T>) {
    let end = log.partition_point(|(t, _)| *t <= tick);
    log[..end].last().cloned().unwrap_or_default()
}
