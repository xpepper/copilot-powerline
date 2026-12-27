# Adding a Segment

When adding a new segment (e.g., `git`, `model`, `duration`):

1. **Create Segment Logic**:
   - Add `src/segments/<segment_name>.rs` with:
     - Pure formatting/calculation functions.
     - A `render_<segment_name>_segment(...) -> Option<String>` function.
     - Comprehensive unit tests covering edge cases.
2. **Update Module Exports**:
   - Register the module in `src/segments/mod.rs`.
   - Add its `NAME` constant to `NAMES` in `src/segments/known.rs`, so `doctor` does not report it as unknown.
3. **Add Segment Configuration**:
   - In `src/config.rs`, add the segment's configuration struct and include it in `Config`.
   - Add sensible defaults so existing user configs continue working without schema errors.
4. **Wire into Renderer**:
   - In `src/main.rs`, match the segment name in the rendering loop and append the formatted string to `rendered_segments`.
