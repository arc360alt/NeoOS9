//! The display scale: how many screen pixels one Platinum pixel covers.
//! Fractional (1.25×, 1.5×…); `i32 * Scale` rounds to whole pixels and
//! `i32 / Scale` rounds down, so geometry code reads like integer maths.

use std::ops::{Div, Mul};

/// In hundredths: 100 is 1×, 150 is 1.5×.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Scale(pub u32);

/// The choices offered in Appearance.
pub const STEPS: &[u32] = &[100, 125, 150, 175, 200, 225, 250, 275, 300];

impl Scale {
    pub const ONE: Scale = Scale(100);

    /// From a setting such as "1.5", "2" or "150%".
    pub fn parse(s: &str) -> Scale {
        let t = s.trim().trim_end_matches('%').trim_end_matches('x');
        let v: f64 = t.parse().unwrap_or(1.0);
        let v = if v >= 10.0 { v / 100.0 } else { v };
        Scale::from_f64(v)
    }

    pub fn from_f64(v: f64) -> Scale {
        Scale(((v.clamp(1.0, 4.0) * 100.0).round() as u32).max(100))
    }

    pub fn f(self) -> f64 {
        self.0 as f64 / 100.0
    }

    /// Whole-number scales (1×, 2×, 3×) draw with plain pixel doubling.
    pub fn is_int(self) -> bool {
        self.0 % 100 == 0
    }

    /// The scale rounded up to a whole number.
    pub fn ceil(self) -> i32 {
        self.0.div_ceil(100) as i32
    }

    /// The scale rounded to the nearest whole number (at least 1).
    pub fn round(self) -> i32 {
        ((self.0 + 50) / 100).max(1) as i32
    }

    /// Screen pixels for `v` Platinum pixels, rounded up.
    pub fn up(self, v: i32) -> i32 {
        (v as i64 * self.0 as i64).div_euclid(100) as i32 + if (v as i64 * self.0 as i64).rem_euclid(100) != 0 { 1 } else { 0 }
    }

    /// Platinum pixels for `v` screen pixels, rounded up.
    pub fn div_up(self, v: i32) -> i32 {
        let n = v as i64 * 100;
        (n.div_euclid(self.0 as i64) + if n.rem_euclid(self.0 as i64) != 0 { 1 } else { 0 }) as i32
    }

    /// Platinum pixels for `v` screen pixels, rounded to nearest (the
    /// inverse of `v * scale`).
    pub fn div_round(self, v: i32) -> i32 {
        ((v as i64 * 200 + self.0 as i64).div_euclid(2 * self.0 as i64)) as i32
    }

    /// "1.5×".
    pub fn label(self) -> String {
        let s = format!("{:.2}", self.f());
        let s = s.trim_end_matches('0').trim_end_matches('.');
        format!("{s}×")
    }

    /// The value saved in settings ("1.5").
    pub fn setting(self) -> String {
        let s = format!("{:.2}", self.f());
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl Mul<Scale> for i32 {
    type Output = i32;
    fn mul(self, s: Scale) -> i32 {
        let n = self as i64 * s.0 as i64;
        // Round half up (also for negative coordinates).
        (n + 50).div_euclid(100) as i32
    }
}

impl Mul<i32> for Scale {
    type Output = i32;
    fn mul(self, v: i32) -> i32 {
        v * self
    }
}

impl Mul<Scale> for u32 {
    type Output = u32;
    fn mul(self, s: Scale) -> u32 {
        ((self as u64 * s.0 as u64 + 50) / 100) as u32
    }
}

impl Div<Scale> for i32 {
    type Output = i32;
    fn div(self, s: Scale) -> i32 {
        (self as i64 * 100).div_euclid(s.0 as i64) as i32
    }
}

impl std::fmt::Display for Scale {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.setting())
    }
}
