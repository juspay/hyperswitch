/// Text as a template engine, or a logger that expands variables, reads it.
pub(super) struct Template<'a>(pub(super) &'a str);

impl Template<'_> {
    /// Whether an expression starts anywhere: `${`, `#{`, `{{`, `{%` or `<%`.
    pub(super) fn has_expression(&self) -> bool {
        self.0
            .as_bytes()
            .windows(2)
            .any(|pair| matches!(pair, [b'$' | b'#' | b'{', b'{'] | [b'{' | b'<', b'%']))
    }
}
