use gpui::{prelude::*, *};

type Draw<T> = Box<dyn Fn(&mut T, &mut Window, &mut Context<T>) -> AnyElement>;

/// A piece of a view that is kept from frame to frame until that view changes. The meters move
/// thirty times a second, and without this everything around them would be built again each time.
pub struct Part<T> {
    owner: WeakEntity<T>,
    draw: Draw<T>,
    _changed: Subscription,
}

impl<T: 'static> Part<T> {
    pub fn new(
        cx: &mut Context<T>,
        draw: impl Fn(&mut T, &mut Window, &mut Context<T>) -> AnyElement + 'static,
    ) -> Entity<Part<T>> {
        let owner = cx.entity();
        cx.new(|cx| Part {
            _changed: cx.observe(&owner, |_, _, cx| cx.notify()),
            owner: owner.downgrade(),
            draw: Box::new(draw),
        })
    }
}

impl<T: 'static> Render for Part<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.owner)
            .update(cx, |owner, cx| (self.draw)(owner, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// Kept pieces aren't measured, so they need to be told their height.
pub fn kept<V: Render>(view: &Entity<V>, height: f32) -> impl IntoElement {
    let size = StyleRefinement::default()
        .w_full()
        .h(px(height))
        .flex_none();
    view.clone().cached(size)
}

pub fn kept_whole<V: Render>(view: &Entity<V>) -> impl IntoElement {
    view.clone().cached(StyleRefinement::default().size_full())
}
