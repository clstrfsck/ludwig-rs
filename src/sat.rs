//! Saturating integer conversion helpers.
//!
//! These helpers centralize conversions that should clamp instead of panicking
//! or wrapping:
//! - signed -> `usize`: negatives clamp to `0`, large positives clamp to `usize::MAX`
//! - `usize` -> signed: large values clamp to the destination type's `MAX`

/// Marker trait for signed integer types supported by [`signed_to_usize`].
pub trait SignedInt: Copy + Ord + From<i8> {}

/// Signed integer types that expose a `MAX` value for saturation.
pub trait SignedMax: SignedInt {
    /// Maximum representable value for the signed type.
    const MAX: Self;
}

macro_rules! impl_signed_int {
    ($($t:ty),* $(,)?) => {
        $(impl SignedInt for $t {})*
    };
}

macro_rules! impl_signed_max {
    ($($t:ty),* $(,)?) => {
        $(impl SignedMax for $t {
            const MAX: Self = <$t>::MAX;
        })*
    };
}

impl_signed_int!(i8, i16, i32, i64, i128, isize);
impl_signed_max!(i8, i16, i32, i64, i128, isize);

/// Converts a signed integer to [`usize`] with saturation.
///
/// Behavior:
/// - values `< 0` become `0`
/// - values that fit are converted exactly
/// - positive values that do not fit become `usize::MAX`
pub fn signed_to_usize<T>(n: T) -> usize
where
    T: SignedInt,
    usize: TryFrom<T>,
{
    match usize::try_from(n) {
        Ok(v) => v,
        Err(_) => {
            if n < T::from(0) {
                0
            } else {
                usize::MAX
            }
        }
    }
}

/// Converts [`usize`] to a signed integer with saturation at the type maximum.
///
/// Behavior:
/// - values that fit are converted exactly
/// - values that do not fit become `T::MAX`
pub fn usize_to_signed<T>(n: usize) -> T
where
    T: SignedMax + TryFrom<usize>,
{
    T::try_from(n).unwrap_or(T::MAX)
}

#[cfg(test)]
mod tests {
    use super::{signed_to_usize, usize_to_signed};

    #[test]
    fn signed_to_usize_clamps_negative_to_zero() {
        assert_eq!(signed_to_usize(-1_i32), 0);
        assert_eq!(signed_to_usize(-123_isize), 0);
    }

    #[test]
    fn signed_to_usize_converts_in_range_exactly() {
        assert_eq!(signed_to_usize(0_i32), 0);
        assert_eq!(signed_to_usize(42_i32), 42);
        assert_eq!(signed_to_usize(7_isize), 7);
    }

    #[test]
    fn signed_to_usize_matches_try_from_or_saturates() {
        let got = signed_to_usize(i128::MAX);
        let expected = usize::try_from(i128::MAX).unwrap_or(usize::MAX);
        assert_eq!(got, expected);
    }

    #[test]
    fn usize_to_signed_converts_in_range_exactly() {
        assert_eq!(usize_to_signed::<i32>(0), 0);
        assert_eq!(usize_to_signed::<i32>(9), 9);
        assert_eq!(usize_to_signed::<isize>(17), 17);
    }

    #[test]
    fn usize_to_signed_clamps_overflow_to_max() {
        let got_i32 = usize_to_signed::<i32>(usize::MAX);
        let expected_i32 = i32::try_from(usize::MAX).unwrap_or(i32::MAX);
        assert_eq!(got_i32, expected_i32);

        let got_isize = usize_to_signed::<isize>(usize::MAX);
        let expected_isize = isize::try_from(usize::MAX).unwrap_or(isize::MAX);
        assert_eq!(got_isize, expected_isize);
    }

    #[test]
    fn usize_to_signed_clamps_overflow_to_max_for_i16() {
        // Note this test assumes that `usize::MAX` > `i16::MAX`, which seems
        // reasonable, even for embedded targets where `usize` might be 16 bits.
        assert!(usize::MAX > i16::MAX as usize);

        let got_i16 = usize_to_signed::<i16>(usize::MAX);
        assert_eq!(got_i16, i16::MAX);
    }
}
