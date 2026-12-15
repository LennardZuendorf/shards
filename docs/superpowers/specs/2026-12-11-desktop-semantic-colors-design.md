# Desktop semantic colors

## Context

The desktop color pass follows the shared [color contract](../../spec/tech/design-system/design-colors.md) and [token contract](../../spec/tech/design-system/design-tokens.md). Both light and dark modes retain their existing preferences. Color values and aliases live in `apps/desktop/src/styles/flint.css`.

## Scope

- Separate warm neutral frame, sidebar, card and detail surfaces.
- Use muted slate-blue for active navigation and tabs. Give selected tasks a warm neutral fill close to the workspace background, distinct from hover.
- Use carnelian for overdue and needs-input states and existing danger actions; use muted green for completion. Keep status icons and text as signals.
- Keep broad surfaces restrained and preserve the existing 4.5:1 text and 3:1 essential control and focus contrast requirements in both themes.
- Leave the preceding layout and scroll changes intact. Add no palette preferences.

## Checks

Verify semantic token and contrast pairs in both themes. Exercise the affected navigation, row, tab and status states in the browser in light and dark modes, including hover and focus. Run the relevant desktop tests and report any remaining visual or contrast limitations.
