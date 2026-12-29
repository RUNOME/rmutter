//! Windows drawn at sizes that do not match whole pixels.

use smithay::{
    backend::renderer::{
        element::{Element, Id, Kind, RenderElement, UnderlyingStorage},
        gles::{GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform, user_data::UserDataMap},
};

/// A part whose edges may be rounded outward, so what is behind them is drawn too.
#[derive(Debug)]
pub struct InsetElement<E> {
    element: E,
    /// How far rounding can push the edge of an area that covers what is behind it.
    margin_px: i32,
}

impl<E> InsetElement<E> {
    /// Allows for areas that were rounded to whole points and then to whole pixels.
    pub fn new(element: E, output_scale: f64) -> Self {
        let margin_px = output_scale.ceil() as i32 + 1;
        Self { element, margin_px }
    }
}

/// Makes an area smaller on every side, or drops it when nothing is left.
fn inset(area: Rectangle<i32, Physical>, margin_px: i32) -> Option<Rectangle<i32, Physical>> {
    let (width, height) = (area.size.w - margin_px * 2, area.size.h - margin_px * 2);
    let corner = area.loc + Point::from((margin_px, margin_px));
    (width > 0 && height > 0).then(|| Rectangle::new(corner, (width, height).into()))
}

impl<E: Element> Element for InsetElement<E> {
    fn id(&self) -> &Id {
        self.element.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.element.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.element.location(scale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.element.src()
    }

    fn transform(&self) -> Transform {
        self.element.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.element.geometry(scale)
    }

    fn damage_since(&self, scale: Scale<f64>, commit: Option<CommitCounter>) -> DamageSet<i32, Physical> {
        self.element.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.element
            .opaque_regions(scale)
            .into_iter()
            .filter_map(|area| inset(area, self.margin_px))
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.element.alpha()
    }

    fn kind(&self) -> Kind {
        self.element.kind()
    }
}

impl<E: RenderElement<GlesRenderer>> RenderElement<GlesRenderer> for InsetElement<E> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        self.element.draw(frame, src, dst, damage, opaque_regions, cache)
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.element.underlying_storage(renderer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_shrink_until_nothing_is_left() {
        let area = |x, y, width, height| Rectangle::new((x, y).into(), (width, height).into());
        assert_eq!(inset(area(10, 20, 30, 40), 1), Some(area(11, 21, 28, 38)));
        assert_eq!(inset(area(0, 0, 2, 40), 1), None);
    }
}
