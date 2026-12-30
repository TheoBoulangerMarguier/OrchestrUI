//! Kickoff library. This crate only proves that the Rust toolchain works.
//! GPUI chrome and product UI are not implemented here.

/// Returns a fixed banner so tests can confirm the library links.
pub fn toolchain_banner() -> &'static str {
    "orchestre-gui toolchain ok"
}

#[cfg(test)]
mod tests {
    use super::toolchain_banner;

    #[test]
    fn banner_is_stable() {
        assert_eq!(toolchain_banner(), "orchestre-gui toolchain ok");
    }
}
