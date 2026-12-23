//! Check of the size options that become a Kubernetes quantity (`sandbox.pvcSize`,
//! `sandbox.readOnlyDataSizeLimit`). `k8s-openapi`'s `Quantity` is a plain string, so a typo would
//! otherwise surface as a rejected PVC or pod at the first run.

use std::sync::LazyLock;

use regex::Regex;

use super::ConfigError;

/// The Kubernetes quantity grammar: a signed decimal number, then a binary suffix, a decimal
/// suffix, an exponent or nothing.
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([+-]?)(\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+|[KMGTPE]i|[numkMGTPE])?$")
        .expect("the quantity pattern is a valid regex")
});

/// `value` in billionths of its unit, rounded up, so that `1000m` and `1` compare equal. `None`
/// for anything but a quantity of at least zero that fits.
pub fn quantity_nanos(value: &str) -> Option<i128> {
    let captures = QUANTITY.captures(value)?;
    if &captures[1] == "-" {
        return None;
    }
    let number = &captures[2];
    let suffix = value.get(captures.get(2)?.end()..)?;
    let (integer, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits: i128 = format!("{integer}{fraction}").parse().ok()?;
    let (exponent, factor): (i32, i128) = match suffix {
        "" => (0, 1),
        "n" => (-9, 1),
        "u" => (-6, 1),
        "m" => (-3, 1),
        "k" => (3, 1),
        "M" => (6, 1),
        "G" => (9, 1),
        "T" => (12, 1),
        "P" => (15, 1),
        "E" => (18, 1),
        "Ki" => (0, 1 << 10),
        "Mi" => (0, 1 << 20),
        "Gi" => (0, 1 << 30),
        "Ti" => (0, 1 << 40),
        "Pi" => (0, 1 << 50),
        "Ei" => (0, 1 << 60),
        exponent => (exponent.get(1..)?.parse().ok()?, 1),
    };
    let power = exponent
        .checked_add(9)?
        .checked_sub(i32::try_from(fraction.len()).ok()?)?;
    let scale = 10_i128.checked_pow(power.unsigned_abs())?;
    let value = digits.checked_mul(factor)?;
    if power >= 0 {
        value.checked_mul(scale)
    } else {
        Some(value / scale + i128::from(value % scale != 0))
    }
}

/// Checks that `value` of option `option` is a Kubernetes quantity above zero.
pub(super) fn validate_positive_quantity(option: &str, value: &str) -> Result<(), ConfigError> {
    let positive = QUANTITY.captures(value).is_some_and(|captures| {
        &captures[1] != "-"
            && captures[2]
                .bytes()
                .any(|digit| matches!(digit, b'1'..=b'9'))
    });
    if positive {
        return Ok(());
    }
    Err(ConfigError::Invalid(format!(
        "`{option}` is {value:?}: use a Kubernetes quantity above zero such as `500Mi`, `10Gi` or \
         `1.5G`"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kubernetes_quantity_above_zero_is_accepted() {
        for value in [
            "10Gi", "500Mi", "1.5G", "10e9", "1E3", "20000m", "+5Gi", ".5", "1E",
        ] {
            assert!(
                validate_positive_quantity("sandbox.pvcSize", value).is_ok(),
                "{value}"
            );
        }
    }

    #[test]
    fn quantities_compare_across_spellings() {
        let nanos = |value| quantity_nanos(value).expect(value);
        assert_eq!(nanos("1000m"), nanos("1"));
        assert_eq!(nanos("1.5Gi"), nanos("1536Mi"));
        assert_eq!(nanos("1e3"), nanos("1k"));
        assert_eq!(nanos("1E"), nanos("1000P"));
        assert_eq!(nanos("0"), 0);
        assert_eq!(nanos("0.1n"), 1);
        assert!(nanos("1G") < nanos("1Gi"));
        for value in ["-1", "lots", "1e99"] {
            assert_eq!(quantity_nanos(value), None, "{value}");
        }
    }

    #[test]
    fn anything_else_is_rejected_naming_the_option() {
        for value in [
            "lots", "0", "0Gi", "0.0", "-1Gi", "10GB", "1.5.0G", "", ".", "1 Gi",
        ] {
            let err = validate_positive_quantity("sandbox.pvcSize", value)
                .expect_err(value)
                .to_string();
            assert!(err.contains("`sandbox.pvcSize`"), "{err}");
        }
    }
}
