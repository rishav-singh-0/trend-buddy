use super::*;

#[derive(Deserialize)]
pub struct Opening {
    pub session: u32,
    pub timestamp: i64,
}

pub fn first_open(opens: &[Opening], after: i64) -> Option<&Opening> {
    opens
        .iter()
        .filter(|o| o.timestamp > after)
        .min_by_key(|o| o.timestamp)
}

pub fn event_orders(exits: Vec<String>, entries: Vec<Target>) -> Decision {
    if exits.is_empty() && entries.is_empty() {
        return hold("no event orders due");
    }
    Decision::EventOrders { exits, entries }
}
