# Desktop semantic colors implementation plan

**Spec:** [Desktop semantic colors](../specs/2026-12-11-desktop-semantic-colors-design.md)

1. **CSS and contrast owner:** Update `flint.css` surface and semantic tokens for both themes. Update the existing contrast checks for the actual text, focus and control pairs. Run the targeted checks and report results.
2. **Component and browser owner:** Apply semantic tokens to active navigation, selected rows, active tabs and overdue, needs-input and completion states while retaining text and icons. Exercise affected states in both themes in the browser, including hover and focus, and run relevant desktop tests. Coordinate token names with the CSS owner.

Preserve the prior layout and scroll slice. Do not introduce palette preferences. Integrate both owners' changes and verify the combined result against the design.
