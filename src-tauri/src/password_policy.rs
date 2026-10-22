//! The password policy for new local-account passwords (account creation,
//! Mac-owner rescue, and recovery-key reset).
//!
//! This is the authority: the UI reads the same `src/password-policy.json`
//! to show the requirements as the user types, but only this check decides.
//! Signing in with an existing password is not re-judged here, so accounts
//! made under the earlier, shorter rule keep working.
//!
//! The check is local. A password never leaves this process to be judged.

use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(serde::Deserialize)]
struct PolicyFile {
    min_length: usize,
    recommended_length: usize,
    max_bytes: usize,
    min_unique: usize,
    min_unpredictable: usize,
    context_words: Vec<String>,
    common: Vec<String>,
}

struct Policy {
    min_length: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    recommended_length: usize,
    max_bytes: usize,
    min_unique: usize,
    min_unpredictable: usize,
    context_words: Vec<String>,
    common: HashSet<String>,
}

fn policy() -> &'static Policy {
    static POLICY: OnceLock<Policy> = OnceLock::new();
    POLICY.get_or_init(|| {
        // Embedded at build time; a malformed file fails the test suite.
        let file: PolicyFile = serde_json::from_str(include_str!("../../src/password-policy.json"))
            .expect("src/password-policy.json is valid");
        Policy {
            min_length: file.min_length,
            recommended_length: file.recommended_length,
            max_bytes: file.max_bytes,
            min_unique: file.min_unique,
            min_unpredictable: file.min_unpredictable,
            context_words: file.context_words,
            common: file.common.into_iter().map(|word| word.to_ascii_lowercase()).collect(),
        }
    })
}

/// The longest password accepted anywhere (new or sign-in), in UTF-8 bytes.
/// It bounds hashing work only; it is far above any human password.
pub fn max_bytes() -> usize {
    policy().max_bytes
}

/// One unmet requirement. The names are shared with the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    TooShort,
    TooLong,
    Control,
    NoUpper,
    NoLower,
    NoNumber,
    NoSymbol,
    Common,
    ContainsName,
    Repetitive,
}

impl Problem {
    /// The name the UI and the shared test vectors use.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn name(self) -> &'static str {
        match self {
            Problem::TooShort => "too_short",
            Problem::TooLong => "too_long",
            Problem::Control => "control",
            Problem::NoUpper => "no_upper",
            Problem::NoLower => "no_lower",
            Problem::NoNumber => "no_number",
            Problem::NoSymbol => "no_symbol",
            Problem::Common => "common",
            Problem::ContainsName => "contains_name",
            Problem::Repetitive => "repetitive",
        }
    }

    /// Plain-language text. Never includes the password.
    pub fn text(self) -> String {
        let p = policy();
        match self {
            Problem::TooShort => format!("use at least {} characters", p.min_length),
            Problem::TooLong => "use a shorter password".to_string(),
            Problem::Control => "remove invisible control characters".to_string(),
            Problem::NoUpper => "add an uppercase letter".to_string(),
            Problem::NoLower => "add a lowercase letter".to_string(),
            Problem::NoNumber => "add a number".to_string(),
            Problem::NoSymbol => "add a symbol or space".to_string(),
            Problem::Common => "avoid common passwords and words".to_string(),
            Problem::ContainsName => "don't include the account name or ARXSHIP".to_string(),
            Problem::Repetitive => format!(
                "use at least {} different characters and avoid runs like aaa, 1234, or abcd",
                p.min_unique
            ),
        }
    }
}

/// Character classes. A symbol is anything that is not a letter, a number,
/// or a control character, so a space counts: passphrases are welcome.
fn is_symbol(character: char) -> bool {
    !character.is_alphanumeric() && !character.is_control()
}

/// The letters a password is built on: ASCII-lowercased, leading and
/// trailing non-letters trimmed, simple substitutions undone, letters kept
/// (any script). A password with no letters at all has an empty skeleton.
/// "P@ssw0rd123!" becomes "password".
fn skeleton(password: &str) -> String {
    let lower = password.to_ascii_lowercase();
    let trimmed = lower.trim_matches(|character: char| !character.is_alphabetic());
    trimmed
        .chars()
        .filter_map(|character| match character {
            letter if letter.is_alphabetic() => Some(letter),
            '0' => Some('o'),
            '1' | '!' => Some('i'),
            '3' => Some('e'),
            '4' | '@' => Some('a'),
            '5' | '$' => Some('s'),
            '7' => Some('t'),
            '8' => Some('b'),
            _ => None,
        })
        .collect()
}

/// How many characters are left once runs of 3+ repeated characters
/// ("aaa", "!!!") or consecutive ASCII letters or digits, up or down
/// ("1234", "abcd", "9876"), are removed. Compared case-insensitively.
fn unpredictable_len(password: &str) -> usize {
    let chars: Vec<char> = password.chars().map(|character| character.to_ascii_lowercase()).collect();
    let mut removed = vec![false; chars.len()];
    let step = |a: char, b: char, by: i64| {
        a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric() && b as i64 - a as i64 == by
    };

    for start in 0..chars.len() {
        for by in [0i64, 1, -1] {
            let mut end = start;
            while end + 1 < chars.len()
                && (if by == 0 { chars[end + 1] == chars[end] } else { step(chars[end], chars[end + 1], by) })
            {
                end += 1;
            }
            if end - start + 1 >= 3 {
                removed[start..=end].iter_mut().for_each(|flag| *flag = true);
            }
        }
    }

    removed.iter().filter(|flag| !**flag).count()
}

/// A common word, or one common word repeated ("passwordpassword").
fn is_common(skeleton: &str, common: &HashSet<String>) -> bool {
    if skeleton.is_empty() {
        return true;
    }
    if common.contains(skeleton) {
        return true;
    }
    let chars: Vec<char> = skeleton.chars().collect();
    (1..chars.len()).any(|size| {
        chars.len().is_multiple_of(size)
            && chars.chunks(size).all(|chunk| chunk == &chars[..size])
            && common.contains(&chars[..size].iter().collect::<String>())
    })
}

/// Every unmet requirement for a new password of `username` (already
/// normalized). Empty means acceptable.
pub fn problems(password: &str, username: &str) -> Vec<Problem> {
    let p = policy();
    let mut found = Vec::new();

    if password.chars().count() < p.min_length {
        found.push(Problem::TooShort);
    }
    if password.len() > p.max_bytes {
        found.push(Problem::TooLong);
    }
    if password.chars().any(char::is_control) {
        found.push(Problem::Control);
    }
    if !password.chars().any(char::is_uppercase) {
        found.push(Problem::NoUpper);
    }
    if !password.chars().any(char::is_lowercase) {
        found.push(Problem::NoLower);
    }
    if !password.chars().any(char::is_numeric) {
        found.push(Problem::NoNumber);
    }
    if !password.chars().any(is_symbol) {
        found.push(Problem::NoSymbol);
    }
    if is_common(&skeleton(password), &p.common) {
        found.push(Problem::Common);
    }

    let lower = password.to_ascii_lowercase();
    let name = username.trim().to_ascii_lowercase();
    if (name.len() >= 3 && lower.contains(&name))
        || p.context_words.iter().any(|word| lower.contains(word.as_str()))
    {
        found.push(Problem::ContainsName);
    }

    if password.chars().collect::<HashSet<char>>().len() < p.min_unique
        || unpredictable_len(password) < p.min_unpredictable
    {
        found.push(Problem::Repetitive);
    }

    found
}

/// The refusal for an unacceptable new password: lists what to change,
/// never the password.
pub fn refusal(found: &[Problem]) -> crate::storage::StorageError {
    let wanted: Vec<String> = found.iter().map(|problem| problem.text()).collect();
    crate::storage::StorageError::new(
        "weak_password",
        format!("Choose a stronger password: {}.", wanted.join(", ")),
    )
}

/// Ok, or the refusal listing what to change.
pub fn check(password: &str, username: &str) -> Result<(), crate::storage::StorageError> {
    let found = problems(password, username);
    if found.is_empty() {
        Ok(())
    } else {
        Err(refusal(&found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Vector {
        password: String,
        username: String,
        problems: Vec<String>,
    }

    fn names(password: &str, username: &str) -> Vec<&'static str> {
        problems(password, username).into_iter().map(Problem::name).collect()
    }

    /// The same vectors run against src/passwordPolicy.ts, so the UI and
    /// this check cannot drift apart.
    #[test]
    fn shared_vectors_match_the_ui() {
        let vectors: Vec<Vector> =
            serde_json::from_str(include_str!("../../src/password-policy.vectors.json")).unwrap();
        assert!(vectors.len() >= 20);
        for vector in vectors {
            let mut want = vector.problems.clone();
            want.sort();
            let mut got: Vec<String> = names(&vector.password, &vector.username).into_iter().map(String::from).collect();
            got.sort();
            assert_eq!(got, want, "vector {:?}", vector.problems);
        }
    }

    #[test]
    fn the_policy_file_is_sane() {
        let p = policy();
        assert_eq!(p.min_length, 12);
        assert!(p.recommended_length >= 14);
        assert!(p.max_bytes >= 1024, "no unnecessary maximum");
        assert!(p.common.contains("password") && p.common.contains("qwerty"));
    }

    #[test]
    fn all_classes_at_the_minimum_length_pass() {
        assert!(names("Tq7#mvRw2pLx", "someone").is_empty());
        assert_eq!("Tq7#mvRw2pLx".chars().count(), 12);
    }

    #[test]
    fn each_missing_class_is_named() {
        assert_eq!(names("tq7#mvrw2plxz", "someone"), ["no_upper"]);
        assert_eq!(names("TQ7#MVRW2PLXZ", "someone"), ["no_lower"]);
        assert_eq!(names("Tqz#mvRwkpLxz", "someone"), ["no_number"]);
        assert_eq!(names("Tq7kmvRw2pLxz", "someone"), ["no_symbol"]);
        assert_eq!(names("Tq7#mvRw2pL", "someone"), ["too_short"]);
    }

    #[test]
    fn long_passphrases_are_supported() {
        let phrase = "Seven violet herons cross the 4th quiet river at dawn";
        assert!(names(phrase, "someone").is_empty());
        let long = format!("Aa1 {}", "harbor lantern meadow ".repeat(40));
        assert!(long.len() > 128 && long.len() <= max_bytes());
        assert!(names(&long, "someone").is_empty(), "no low cap on length");
        let too_long = format!("Aa1 {}", "x".repeat(max_bytes()));
        assert!(names(&too_long, "someone").contains(&"too_long"));
    }

    #[test]
    fn common_and_derived_passwords_are_refused() {
        for weak in ["Password123!", "P@ssw0rd2024!", "Welcome123!!", "Qwerty12345!", "Summer2026!!", "PasswordPassword1!"] {
            assert!(names(weak, "someone").contains(&"common") || names(weak, "someone").contains(&"too_short"), "{weak}");
        }
        assert!(names("Mallard-Pond-77!", "mallard").contains(&"contains_name"));
        assert!(names("My-Arxship-Key-7", "someone").contains(&"contains_name"));
        assert!(names("Aa1!Aa1!Aa1!Aa1!", "someone").contains(&"repetitive"));
        assert_eq!(names("123456789Ab!", "someone"), ["repetitive"]);
        assert_eq!(names("Zq!aaaaaaaaaaa7", "someone"), ["repetitive"]);
        assert_eq!(unpredictable_len("Spring-Lake-12345"), 12);
    }

    #[test]
    fn no_fixed_pattern_is_required() {
        for good in ["Tq7#mvRw2pLx", "lantern 9 Orbit quietly", "Ж7!жёлтыйДом", "xX 4 ~~ kettle drum"] {
            assert!(names(good, "someone").is_empty(), "{good}: {:?}", names(good, "someone"));
        }
    }

    #[test]
    fn a_refusal_names_requirements_but_never_the_password() {
        let secret = "secretive";
        let err = check(secret, "someone").unwrap_err();
        assert_eq!(err.code, "weak_password");
        assert!(!err.message.contains(secret));
    }
}
