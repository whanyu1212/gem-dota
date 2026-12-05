//! Align chats with removals of the same rune type. Maximize pairs, then minimize
//! the sum of tick gaps. Equal scores prefer a pair, then skipping the chat.

use std::collections::HashMap;

use super::{Rune, RuneChat};

const MATCH_TICKS: u32 = 2;

#[derive(Clone, Copy)]
enum Item {
    Chat(usize),
    Removal(usize),
}

#[derive(Clone, Copy)]
struct TimedIndex {
    tick: u32,
    index: usize,
}

pub(super) fn match_removals(runes: &mut [Rune], chats: &mut [RuneChat]) {
    let mut groups: HashMap<i64, Vec<(u32, Item)>> = HashMap::new();
    for (i, chat) in chats.iter().enumerate() {
        groups
            .entry(chat.rune_type)
            .or_default()
            .push((chat.tick, Item::Chat(i)));
    }
    for (i, rune) in runes.iter().enumerate() {
        if let (Some(end), Some(group)) = (rune.end_tick, groups.get_mut(&rune.rune_type)) {
            group.push((end, Item::Removal(i)));
        }
    }

    for items in groups.values_mut() {
        items.sort_by_key(|&(tick, item)| {
            (
                tick,
                match item {
                    Item::Chat(_) => 0,
                    Item::Removal(i) => runes[i].spawn_tick,
                },
            )
        });
        // No valid pair can cross a gap larger than the matching window.
        for stretch in items.chunk_by(|a, b| b.0 - a.0 <= MATCH_TICKS) {
            let mut events = Vec::new();
            let mut removals = Vec::new();
            for &(tick, item) in stretch {
                match item {
                    Item::Chat(index) => events.push(TimedIndex { tick, index }),
                    Item::Removal(index) => removals.push(TimedIndex { tick, index }),
                }
            }
            align(&events, &removals, &mut |chat, rune| {
                runes[rune].outcome = chats[chat].outcome;
                runes[rune].player_id = Some(chats[chat].player_id);
                chats[chat].matched = true;
            });
        }
    }
}

fn align(chats: &[TimedIndex], runes: &[TimedIndex], pair: &mut impl FnMut(usize, usize)) {
    if chats.is_empty() || runes.is_empty() {
        return;
    }
    if let [chat] = chats {
        // Traceback starts at the end, so the latest equally close removal wins.
        if let Some(rune) = runes
            .iter()
            .rev()
            .min_by_key(|rune| rune.tick.abs_diff(chat.tick))
        {
            if rune.tick.abs_diff(chat.tick) <= MATCH_TICKS {
                pair(chat.index, rune.index);
            }
        }
        return;
    }
    let middle = chats.len() / 2;
    let split = midpoint(chats, runes, middle);
    align(&chats[..middle], &runes[..split], pair);
    align(&chats[middle..], &runes[split..], pair);
}

#[derive(Default, Clone, Copy)]
struct Cell {
    score: (usize, i64), // (pair count, negative total tick gap)
    middle_column: usize,
}

// Carry the column where the chosen traceback crosses the middle chat row.
// Recursing on its two halves recovers the exact pairs with only one row of storage.
fn midpoint(chats: &[TimedIndex], runes: &[TimedIndex], middle: usize) -> usize {
    let mut row = vec![Cell::default(); runes.len() + 1];
    for (i, chat) in chats.iter().enumerate() {
        let mut diagonal = row[0];
        for (j, rune) in runes.iter().enumerate() {
            let above = row[j + 1];
            let left = row[j];
            let mut best = if above.score >= left.score {
                above
            } else {
                left
            };
            let gap = chat.tick.abs_diff(rune.tick);
            let paired = (diagonal.score.0 + 1, diagonal.score.1 - i64::from(gap));
            if gap <= MATCH_TICKS && paired >= best.score {
                best = Cell {
                    score: paired,
                    ..diagonal
                };
            }
            if i + 1 == middle {
                best.middle_column = j + 1;
            }
            row[j + 1] = best;
            diagonal = above;
        }
    }
    row[runes.len()].middle_column
}
