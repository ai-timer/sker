pub const MAX_L1_GUIDANCE_TOKENS: usize = 300;

pub fn count_guidance_tokens(text: &str) -> usize {
    text.split_whitespace().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_guidance_tokens_consistently() {
        assert_eq!(count_guidance_tokens(" one\ttwo\nthree "), 3);
        assert_eq!(MAX_L1_GUIDANCE_TOKENS, 300);
    }
}
