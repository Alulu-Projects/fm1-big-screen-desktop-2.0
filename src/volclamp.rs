//! Volume Clamping: the kid-safe volume cap of our SLOOP Big Screen build (sloop_src branch kid-safe-volume:
//! volcap.c, fm1bs_panel.c FM1BS_VOLCLAMP). MASTER's whole travel is scaled onto 0 .. the clamp, so the FM-1 is never
//! louder than that, whoever turns the knob.
//!
//! - to the FM-1: `F0 7D 'F' 'S' 0F v F7` sets it (v 10..99 %; 0 OFF; 1..9 read as 10; 100..127 OFF);
//!   `F0 7D 'F' 'S' 0F F7` only asks;
//! - from the FM-1: `F0 7D 'F' 'S' 0F v F7` (v 0 OFF, 10..99 clamping on), as the answer and again whenever it changes
//!   (also when set on the FM-1 itself: ENV + LFO held 1 s, then MASTER). A firmware without it never answers: the app
//!   then shows no Volume clamping control.
//!
//! On the FM-1, PLAY glows dim red while clamping is on (and the app shows a red "Volume clamping on" light).

/// Ask for the clamp.
pub const ASK: [u8; 6] = [0xF0, 0x7D, b'F', b'S', 0x0F, 0xF7];

/// The clamps the app offers, after OFF: 10 % .. 95 % (100 % would be no clamp at all: that's OFF).
pub fn choices() -> impl Iterator<Item = u8> {
    (10..=95).step_by(5)
}

/// Set the clamp: `None` (or anything outside 10..99) = OFF.
pub fn set(pct: Option<u8>) -> [u8; 7] {
    let v = pct.filter(|p| (10..=99).contains(p)).unwrap_or(0);
    [0xF0, 0x7D, b'F', b'S', 0x0F, v, 0xF7]
}

/// The FM-1's answer, if this is one: `Some(None)` OFF, `Some(Some(p))` clamping at p %.
pub fn answer(m: &[u8]) -> Option<Option<u8>> {
    if m.len() != 7 || m[..5] != [0xF0, 0x7D, b'F', b'S', 0x0F] || m[6] != 0xF7 {
        return None;
    }
    match m[5] {
        0 => Some(None),
        p @ 10..=99 => Some(Some(p)),
        _ => None, // (not something our firmware says)
    }
}

/// As the control says it: "OFF" / "33%".
pub fn name(pct: Option<u8>) -> String {
    pct.map_or("OFF".into(), |p| format!("{p}%"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        assert_eq!(ASK, [0xF0, 0x7D, 0x46, 0x53, 0x0F, 0xF7]);
        assert_eq!(set(Some(33)), [0xF0, 0x7D, b'F', b'S', 0x0F, 33, 0xF7]);
        assert_eq!(set(None), [0xF0, 0x7D, b'F', b'S', 0x0F, 0, 0xF7]);
        assert_eq!(set(Some(100))[5], 0, "100 % is no clamp: OFF");
        assert_eq!(set(Some(5))[5], 0, "never a clamp the firmware would read otherwise");
        assert_eq!(set(Some(99))[5], 99);
    }

    #[test]
    fn answers() {
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'S', 0x0F, 0, 0xF7]), Some(None));
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'S', 0x0F, 33, 0xF7]), Some(Some(33)));
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'S', 0x0F, 10, 0xF7]), Some(Some(10)));
        assert_eq!(answer(&ASK), None, "our own question isn't an answer");
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'S', 0x0F, 120, 0xF7]), None);
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'S', 0x0B, 16, 0xF7]), None, "the screen's brightness is another message");
        assert_eq!(answer(&[0xF0, 0x7D, b'F', b'L', 0x0F, 33, 0xF7]), None);
    }

    #[test]
    fn the_menu() {
        let c: Vec<u8> = choices().collect();
        assert_eq!(c.first(), Some(&10));
        assert_eq!(c.last(), Some(&95));
        assert_eq!(c.len(), 18);
        assert!(c.iter().all(|&p| set(Some(p))[5] == p && answer(&set(Some(p))) == Some(Some(p))));
        assert_eq!(name(None), "OFF");
        assert_eq!(name(Some(33)), "33%");
    }
}
