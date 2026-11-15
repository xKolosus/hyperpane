# Widgets on main: names and APIs

Kept current as widgets land, so branches (InvoiceApp's `stage1-editor`) merge them instead of
rebuilding them. All additions are additive; nothing existing changed its signature.

## Overlays and dialogs (cd0dbd3)

- `Ui::overlay(Overlay, Style) -> Id`: a hidden layer whose root is a column; add children
  to it as usual. `Ui::open(id)`, `Ui::close(id)`, `Ui::is_open(id)`, `Ui::top_overlay()`,
  `Ui::set_overlay(id, Overlay)`, `Ui::layer_of(node)`.
- `Overlay { place, modal, scrim, shadow, close_on_escape, close_on_outside,
  arrows_move_focus }`; `Overlay::dialog()` (centred, modal, scrim, Esc) and
  `Overlay::popup(anchor)` (below the anchor, Esc or a press outside, arrows).
- `Place::Center | Place::Below(Id) | Place::At(x, y)`.
- Opening focuses the layer's first focusable node; Tab is trapped in the top layer;
  closing gives the focus back.
- `UiEvent::Closed(id)` when a layer closes itself (Esc, press outside). A press outside
  arrives through `Ui::take_events()`, which the Win32 window already dispatches; tests
  that call `mouse_down` should collect it.

## Choice (drop-down) (cd0dbd3)

- `Choice::new(&["21 %", "10 %"], selected, font, size, color)`; colours `hover_fill`,
  `popup_fill`, `popup_border` are public fields.
- `Ui::choice(parent, Choice, Style) -> Id`, `Ui::choice_selected(id)`,
  `Ui::set_choice_selected(id, i)` (no event), `Ui::choice_ref(id)`.
- Click, Enter, Space or `Key::F4` open the popup; Up/Down/Home/End change the selection
  while closed. Picking an option sends `UiEvent::Changed(choice)`.
- `Kind::Choice` is a new variant: exhaustive matches on `Kind` need an arm.

## Next on main, in this order

Keyboard shortcuts, dark theme, multi-line text with wrapping, toggle and swatch, list
virtualisation, font fallback, AccessKit. The editable grid stays on `stage1-editor`.
