//! Shared input validation rules.

/// A username or password does not satisfy the public input contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationError {
    InvalidUsername,
    PasswordTooLong,
    InvalidPasswordLength,
}

/// Validates a username according to the account contract.
pub fn validate_username(username: &str) -> Result<(), ValidationError> {
    let bytes = username.as_bytes();
    if !(3..=32).contains(&bytes.len()) || !bytes[0].is_ascii_alphabetic() {
        return Err(ValidationError::InvalidUsername);
    }

    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return Err(ValidationError::InvalidUsername);
    }

    Ok(())
}

/// Validates a password, checking its UTF-8 byte limit before its character count.
pub fn validate_password(password: &str) -> Result<(), ValidationError> {
    if password.len() > 512 {
        return Err(ValidationError::PasswordTooLong);
    }

    let character_count = password.chars().count();
    if !(12..=128).contains(&character_count) {
        return Err(ValidationError::InvalidPasswordLength);
    }

    Ok(())
}

/// Validates and lowercases an ASCII username.
pub fn normalize_username(username: &str) -> Result<String, ValidationError> {
    validate_username(username)?;
    Ok(username.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{ValidationError, normalize_username, validate_password, validate_username};

    #[test]
    fn normalizes_valid_usernames_to_lowercase() {
        assert_eq!(normalize_username("Alice_7"), Ok("alice_7".to_owned()));
    }

    #[test]
    fn rejects_invalid_usernames() {
        for username in ["ab", "7alice", "alice-name", "a name", "álîce"] {
            assert_eq!(
                validate_username(username),
                Err(ValidationError::InvalidUsername)
            );
        }
        assert_eq!(
            validate_username(&"a".repeat(33)),
            Err(ValidationError::InvalidUsername)
        );
    }

    #[test]
    fn accepts_username_length_boundaries() {
        assert_eq!(validate_username("abc"), Ok(()));
        assert_eq!(validate_username(&format!("a{}", "b".repeat(31))), Ok(()));
    }

    #[test]
    fn validates_password_byte_limit_before_character_count() {
        assert_eq!(validate_password(&"💥".repeat(128)), Ok(()));
        assert_eq!(
            validate_password(&"💥".repeat(129)),
            Err(ValidationError::PasswordTooLong)
        );
        assert_eq!(
            validate_password("short"),
            Err(ValidationError::InvalidPasswordLength)
        );
        assert_eq!(
            validate_password(&"a".repeat(129)),
            Err(ValidationError::InvalidPasswordLength)
        );
    }
}
