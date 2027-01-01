pub(super) const DAY: i64 = 86_400_000;
pub(super) fn due(published: i64, started: i64, slot: i64, last: Option<i64>) -> bool {
    let age = started.saturating_sub(published);
    (0..=4 * DAY).contains(&age)
        && last
            .is_none_or(|prev| slot > prev && (age < 2 * DAY || slot.saturating_sub(prev) >= DAY))
}
