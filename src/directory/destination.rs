//! The exact remote number for one outbound leg. It is never a dial string,
//! socket address, directory record or account credential.

/// Validated ASL number with its original digit sequence.
#[derive(Clone)]
pub struct Destination(String);

impl Destination {
    /// Reject addresses and dial strings before consulting any backend.
    pub fn parse(number: String) -> Option<Self> {
        if !(1..=63).contains(&number.len()) || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self(number))
    }

    /// Return the original digits, including leading zeroes.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::Destination;

    #[test]
    fn preserves_the_exact_numeric_identity_without_integer_conversion() {
        for number in ["0", "00042", "123", &"9".repeat(63)] {
            let destination = Destination::parse(number.to_owned()).unwrap();
            assert_eq!(destination.as_str(), number);
        }
    }

    #[test]
    fn rejects_malformed_numbers_and_network_targets() {
        for number in [
            "",
            &"1".repeat(64),
            " 123",
            "123 ",
            "123\0",
            "x",
            "123/1",
            "+123",
            "12.3",
            "١٢٣",
            "radio@example/123",
            "123,192.0.2.1",
            "192.0.2.1:4569",
            "[2001:db8::1]:4569",
        ] {
            assert!(Destination::parse(number.into()).is_none());
        }
    }
}
