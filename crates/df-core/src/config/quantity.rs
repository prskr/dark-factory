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
