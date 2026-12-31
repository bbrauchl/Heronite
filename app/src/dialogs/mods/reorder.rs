use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::tr;

use super::ModsPanel;
use crate::icons::Icon;
use crate::theme;
use crate::ui::icon;

#[derive(Default)]
pub(super) struct Selection {
    pub ids: HashSet<String>,
    anchor: Option<String>,
}

impl Selection {
    /// Move each selected run by one visible slot. A menu on an unselected
    /// mod always operates on that row alone.
    pub fn step(&self, rows: &[String], row: usize, down: bool) -> Option<Vec<usize>> {
        let selected = |i: usize| if self.ids.contains(&rows[row]) { self.ids.contains(&rows[i]) } else { i == row };
        let mut order: Vec<_> = (0..rows.len()).collect();
        for i in 1..rows.len() {
            let (from, to) = if down { (rows.len() - i - 1, rows.len() - i) } else { (i, i - 1) };
            if selected(order[from]) && !selected(order[to]) {
                order.swap(from, to);
            }
        }
        (!order.iter().copied().eq(0..rows.len())).then_some(order)
    }

    pub fn clear(&mut self) -> bool {
        let had_selection = !self.ids.is_empty();
        self.ids.clear();
        self.anchor = None;
        had_selection
    }

    fn retain_visible(&mut self, rows: &[String]) {
        if self.ids.is_empty() && self.anchor.is_none() {
            return;
        }
        let visible: HashSet<_> = rows.iter().collect();
        self.ids.retain(|id| visible.contains(id));
        if self.anchor.as_ref().is_some_and(|id| !visible.contains(id)) {
            self.anchor = None;
        }
    }

    pub fn click(&mut self, rows: &[String], row: usize, modifiers: Modifiers) {
        let key = &rows[row];
        let additive = modifiers.control || modifiers.platform;
        if !additive {
            self.ids.clear();
        }
        if modifiers.shift {
            let anchor = self.anchor.as_ref().and_then(|id| rows.iter().position(|r| r == id)).unwrap_or(row);
            self.ids.extend(rows[anchor.min(row)..=anchor.max(row)].iter().cloned());
            self.anchor.get_or_insert_with(|| key.clone());
        } else {
            if !self.ids.insert(key.clone()) {
                self.ids.remove(key);
            }
            self.anchor = Some(key.clone());
        }
    }
}

#[derive(Default)]
pub(super) struct Reorder {
    pub selection: Selection,
    layout: Option<Layout>,
    drag: Option<Drag>,
    revision: u64,
}

impl Reorder {
    pub fn visible(&self) -> Option<Rc<[String]>> {
        self.layout.as_ref().map(|layout| layout.rows.clone())
    }

    pub fn cancel(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

#[derive(Clone)]
struct Layout {
    rows: Rc<[String]>,
    bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Insertion {
    row: usize,
    after: bool,
}

struct Drag {
    rows: Rc<[String]>,
    source: usize,
    selected: Vec<usize>,
    insertion: Option<Insertion>,
    order: Vec<usize>,
    shifts: HashMap<usize, Pixels>,
    revision: u64,
    last_frame: Instant,
}

pub(super) struct OrderView {
    pub rows: Rc<[String]>,
    bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    pub order: Vec<usize>,
}

#[derive(Clone)]
struct HandleDrag;

struct DragChip {
    name: SharedString,
    count: usize,
}

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::ui::glass::glass_menu_surface(theme::R_ITEM)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(13.5))
            .text_color(theme::text_primary())
            .child(icon(Icon::DragIndicator, px(16.), theme::text_dim()))
            .child(self.name.clone())
            .children((self.count > 1).then(|| div().text_color(theme::text_muted()).child(format!("×{}", self.count))))
    }
}

impl ModsPanel {
    pub(super) fn order_view(&mut self, rows: Rc<[String]>, scroll: ScrollHandle) -> OrderView {
        self.reorder.selection.retain_visible(&rows);
        if self.reorder.drag.as_ref().is_some_and(|drag| drag.rows != rows) {
            self.reorder.cancel();
        }
        let order = self.reorder.drag.as_ref().map_or_else(|| (0..rows.len()).collect(), |drag| drag.order.clone());
        let bounds = Rc::new(RefCell::new(vec![None; rows.len()]));
        self.reorder.layout = Some(Layout { bounds: bounds.clone(), rows: rows.clone(), scroll });
        OrderView { rows, order, bounds }
    }

    pub(super) fn reorder_handle(&self, id: &str, row: usize, name: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        let entity = cx.entity().downgrade();
        div()
            .id(format!("mods-drag-{id}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(20.))
            .h(px(40.))
            .rounded(px(6.))
            .cursor(CursorStyle::OpenHand)
            .hover(|s| s.bg(theme::white_a(0.06)))
            .tooltip(crate::ui::tooltip_titled(
                tr!("Drag to change the order"),
                tr!("Ctrl-click to select several rows. Shift-click to select a range."),
            ))
            .on_drag(HandleDrag, move |_, _, window, cx| {
                let count = entity.update(cx, |this, cx| this.start_reorder(row, window, cx)).unwrap_or(1);
                cx.new(|_| DragChip { name: name.clone(), count })
            })
            .child(icon(Icon::DragIndicator, px(18.), theme::text_dim()))
    }

    pub(super) fn order_row(&self, view: &OrderView, index: usize, position: usize, content: AnyElement) -> AnyElement {
        let key = &view.rows[index];
        let selected = self.reorder.selection.ids.contains(key);
        let drag = self.reorder.drag.as_ref();
        let moving = drag.is_some_and(|drag| drag.selected.binary_search(&index).is_ok());
        let bounds = view.bounds.clone();
        let row = div()
            .id(format!("mods-reorder-row-{key}"))
            .relative()
            .flex_none()
            .when(position > 0, |row| row.border_t_1().border_color(theme::row_separator()))
            .child(canvas(move |area, _, _| bounds.borrow_mut()[index] = Some(area), |_, _, _, _| {}).absolute().inset_0());
        let tile = div()
            .rounded(px(theme::R_ITEM))
            .when(selected, |tile| tile.bg(theme::accent_wash()))
            .when(moving, |tile| tile.opacity(0.42))
            .child(content);
        let tile = match drag.and_then(|drag| drag.shifts.get(&index).map(|&delta| (drag.revision, delta))) {
            Some((revision, delta)) if theme::animations() => tile
                .with_animation(
                    SharedString::from(format!("mods-shift-{key}-{revision}")),
                    Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()),
                    move |tile, t| tile.relative().top(delta * (1. - t)),
                )
                .into_any_element(),
            _ => tile.into_any_element(),
        };
        row.child(tile).into_any_element()
    }

    pub(super) fn order_drop_area(&self, card: Div, cx: &mut Context<Self>) -> Stateful<Div> {
        card.id("mods-reorder").on_drop::<HandleDrag>(cx.listener(|this, _, window, cx| {
            this.preview_reorder(window.mouse_position(), false, cx);
            if let Some(drag) = this.reorder.drag.take() {
                this.service.update(cx, |s, cx| s.reorder_visible(&this.key, &drag.rows, &drag.order, cx));
                cx.notify();
            }
            cx.stop_propagation();
        }))
    }

    fn start_reorder(&mut self, source: usize, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let Some(layout) = &self.reorder.layout else { return 0 };
        let rows = layout.rows.clone();
        if !self.reorder.selection.ids.contains(&rows[source]) {
            self.reorder.selection.click(&rows, source, Modifiers::default());
        }
        let selected: Vec<_> = (0..rows.len()).filter(|&i| self.reorder.selection.ids.contains(&rows[i])).collect();
        let count = selected.len();
        let order = (0..rows.len()).collect();
        self.reorder.drag =
            Some(Drag { rows, source, selected, order, insertion: None, shifts: HashMap::new(), revision: 0, last_frame: Instant::now() });
        self.reorder_frame(window, cx);
        cx.notify();
        count
    }

    fn reorder_frame(&self, window: &Window, cx: &Context<Self>) {
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            entity
                .update(cx, |this, cx| {
                    if this.reorder.drag.is_none() {
                        return;
                    }
                    if !cx.has_active_drag() {
                        this.reorder.cancel();
                        cx.notify();
                        return;
                    }
                    if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
                        cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                    }
                    this.preview_reorder(window.mouse_position(), true, cx);
                    this.reorder_frame(window, cx);
                })
                .ok();
        });
    }

    fn preview_reorder(&mut self, pointer: Point<Pixels>, autoscroll: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.reorder.layout else { return };
        let Some(drag) = self.reorder.drag.as_mut() else { return };
        let bounds = layout.bounds.borrow();
        let viewport = layout.scroll.bounds();
        let Some(source) = bounds[drag.source] else { return };
        let now = Instant::now();
        let dt = now.duration_since(drag.last_frame).as_secs_f32().min(0.05);
        drag.last_frame = now;
        if pointer.x < source.left() || pointer.x > source.right() || !viewport.contains(&pointer) {
            return;
        }
        if autoscroll {
            let offset = layout.scroll.offset();
            let speed = scroll_speed(pointer.y, viewport.top(), viewport.bottom());
            let y = (offset.y + speed * dt).clamp(-layout.scroll.max_offset().y, px(0.));
            if y != offset.y {
                layout.scroll.set_offset(point(offset.x, y));
                cx.notify();
            }
        }
        if drag.insertion.is_none() && source.contains(&pointer) {
            return;
        }
        let targets = drag.order.iter().copied().filter(|&i| drag.selected.binary_search(&i).is_err());
        let insertion = insertion_at(targets.filter_map(|i| bounds[i].map(|b| (i, b.center().y))), pointer.y);
        if insertion == drag.insertion {
            return;
        }
        let Some(insertion) = insertion else { return };
        let order = preview_order(drag.rows.len(), &drag.selected, insertion);
        let Some(mut top) = drag.order.first().and_then(|&i| bounds[i]).map(|b| b.top()) else { return };
        let mut shifts = HashMap::new();
        for &i in &order {
            if let Some(b) = bounds[i] {
                if drag.selected.binary_search(&i).is_err() && b.top() != top {
                    shifts.insert(i, b.top() - top);
                }
                top += b.size.height;
            }
        }
        self.reorder.revision += 1;
        drag.revision = self.reorder.revision;
        drag.shifts = shifts;
        drag.insertion = Some(insertion);
        drag.order = order;
        cx.notify();
    }
}

fn scroll_speed(y: Pixels, top: Pixels, bottom: Pixels) -> Pixels {
    let band = px(56.).min((bottom - top) / 2.);
    if band <= px(0.) {
        return px(0.);
    }
    let toward_top = f32::from((top + band - y).max(px(0.))) / f32::from(band);
    let toward_bottom = f32::from((y - bottom + band).max(px(0.))) / f32::from(band);
    px(920. * (toward_top.powi(2) - toward_bottom.powi(2)))
}

fn insertion_at(rows: impl Iterator<Item = (usize, Pixels)>, y: Pixels) -> Option<Insertion> {
    let mut last = None;
    for (row, center) in rows {
        if y < center {
            return Some(Insertion { row, after: false });
        }
        last = Some(Insertion { row, after: true });
    }
    last
}

fn preview_order(count: usize, selected: &[usize], insertion: Insertion) -> Vec<usize> {
    let mut order: Vec<_> = (0..count).filter(|i| selected.binary_search(i).is_err()).collect();
    if let Some(index) = order.iter().position(|&i| i == insertion.row) {
        let index = index + usize::from(insertion.after);
        order.splice(index..index, selected.iter().copied());
    }
    order
}

#[cfg(test)]
mod tests {
    use super::{insertion_at, preview_order, px, scroll_speed, HashSet, Insertion, Modifiers, Selection};

    #[test]
    fn ctrl_toggles_and_shift_selects_from_the_anchor_in_display_order() {
        let rows = ["a", "b", "c", "d"].map(String::from);
        let mut s = Selection::default();
        let ctrl = Modifiers { control: true, ..Default::default() };
        s.click(&rows, 0, Modifiers::default());
        s.click(&rows, 3, ctrl);
        assert_eq!(s.ids, HashSet::from(["a".into(), "d".into()]));
        s.click(&rows, 3, ctrl);
        assert_eq!(s.ids, HashSet::from(["a".into()]));
        s.click(&rows, 2, Modifiers { shift: true, ..ctrl });
        assert_eq!(s.ids, HashSet::from(["a".into(), "c".into(), "d".into()]));
        s.click(&rows, 1, Modifiers { shift: true, ..Default::default() });
        assert_eq!(s.ids, HashSet::from(["b".into(), "c".into(), "d".into()]));
        s.click(&rows, 0, Modifiers::default());
        assert_eq!(s.ids, HashSet::from(["a".into()]));
    }

    #[test]
    fn hidden_rows_and_range_anchor_leave_the_selection() {
        let rows = ["a", "b", "c"].map(String::from);
        let mut s = Selection::default();
        s.click(&rows, 0, Modifiers::default());
        s.click(&rows, 2, Modifiers { shift: true, ..Default::default() });
        s.retain_visible(&rows[1..]);
        assert_eq!(s.ids, HashSet::from(["b".into(), "c".into()]));
        assert!(s.anchor.is_none());
        s.click(&rows[1..], 1, Modifiers { shift: true, ..Default::default() });
        assert_eq!(s.ids, HashSet::from(["c".into()]));
    }

    #[test]
    fn menu_moves_runs_one_visible_slot_or_a_single_unselected_row() {
        let rows = ["a", "b", "c", "d", "e"].map(String::from);
        let mut s = Selection::default();
        s.ids.extend(["b".into(), "c".into(), "e".into()]);
        assert_eq!(s.step(&rows, 1, false).unwrap(), [1, 2, 0, 4, 3]);
        assert_eq!(s.step(&rows, 2, true).unwrap(), [0, 3, 1, 2, 4]);
        assert_eq!(s.step(&rows, 3, true).unwrap(), [0, 1, 2, 4, 3]);
        assert_eq!(s.step(&rows, 0, false), None);
    }

    #[test]
    fn a_discontiguous_selection_moves_as_a_block_at_either_edge() {
        let rows = || [(0, px(20.)), (2, px(60.)), (4, px(100.))].into_iter();
        assert_eq!(preview_order(5, &[1, 3], insertion_at(rows(), px(3.)).unwrap()), [1, 3, 0, 2, 4]);
        assert_eq!(preview_order(5, &[1, 3], insertion_at(rows(), px(120.)).unwrap()), [0, 2, 4, 1, 3]);
        assert_eq!(insertion_at(rows(), px(38.)), Some(Insertion { row: 2, after: false }));
    }

    #[test]
    fn drag_scroll_accelerates_toward_both_viewport_edges() {
        let speed = |y| scroll_speed(px(y), px(100.), px(500.));
        assert!(speed(101.) > speed(135.) && speed(135.) > px(0.));
        assert_eq!(speed(300.), px(0.));
        assert!(speed(499.) < speed(465.) && speed(465.) < px(0.));
    }
}
