use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    Start,
    Move,
    End,
}

pub struct Drag {
    pub phase: DragPhase,
    pub position: Point<Pixels>,
    /// Where the view was when it was last drawn.
    pub bounds: Bounds<Pixels>,
    pub modifiers: Modifiers,
    /// 2 for the second press of a double click.
    pub clicks: usize,
}

/// A view that follows the mouse from a press inside of it until the release, wherever that is.
pub trait DragTarget: Sized + 'static {
    fn is_dragging(&self) -> bool;
    fn drag(&mut self, drag: Drag, window: &mut Window, cx: &mut Context<Self>);
}

/// Call from a `canvas` paint callback. The listeners belong to the window on purpose: capturing
/// the pointer ties it to a hitbox that is gone after the next frame.
pub fn track<T: DragTarget>(view: &Entity<T>, hitbox: &Hitbox, window: &mut Window) {
    let bounds = hitbox.bounds;
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                let drag = Drag {
                    phase: DragPhase::Start,
                    position: event.position,
                    bounds,
                    modifiers: event.modifiers,
                    clicks: event.click_count,
                };
                view.update(cx, |view, cx| view.drag(drag, window, cx));
            }
        }
    });
    window.on_mouse_event({
        let view = view.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() && view.read(cx).is_dragging() {
                let is_held = event.pressed_button == Some(MouseButton::Left);
                let drag = Drag {
                    phase: if is_held {
                        DragPhase::Move
                    } else {
                        DragPhase::End
                    },
                    position: event.position,
                    bounds,
                    modifiers: event.modifiers,
                    clicks: 1,
                };
                view.update(cx, |view, cx| view.drag(drag, window, cx));
            }
        }
    });
    window.on_mouse_event({
        let view = view.clone();
        move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture() && view.read(cx).is_dragging() {
                let drag = Drag {
                    phase: DragPhase::End,
                    position: event.position,
                    bounds,
                    modifiers: event.modifiers,
                    clicks: event.click_count,
                };
                view.update(cx, |view, cx| view.drag(drag, window, cx));
            }
        }
    });
}
