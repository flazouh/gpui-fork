// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    AtlasTextureId, AtlasTile, Background, Bounds, ContentMask, Corners, Edges, Hsla, Pixels,
    Point, Radians, ScaledPixels, Size, SpriteAnimation, bounds_tree::BoundsTree, point,
};
use std::{
    fmt::Debug,
    iter::Peekable,
    ops::{Add, Range, Sub},
    slice,
    sync::Arc,
};

#[allow(non_camel_case_types, unused)]
#[expect(missing_docs)]
pub type PathVertex_ScaledPixels = PathVertex<ScaledPixels>;

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub(crate) paint_operations: Vec<PaintOperation>,
    primitive_bounds: BoundsTree<ScaledPixels>,
    layer_stack: Vec<DrawOrder>,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<Path<ScaledPixels>>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    /// Content painted apart and put on the scene as one: see [`Group`].
    pub groups: Vec<Group>,
    /// Content of cached views, each put on the scene as one: see [`RetainedChunk`].
    pub retained_chunks: Vec<RetainedChunk>,
    covered: Option<Bounds<ScaledPixels>>,
    summary: SceneSummary,
}

/// What a cached view painted, kept from the frame it painted in and put on its parent's scene as one entry, so
/// a frame where the view is clean neither copies nor sorts the view's primitives again. A renderer draws `scene` at
/// `order`, or draws a copy it keeps under `layer_id` for as long as `generation` stays the same.
#[derive(Clone)]
#[expect(missing_docs)]
pub struct RetainedChunk {
    pub order: DrawOrder,
    /// What the content covers, cut to its content masks.
    pub bounds: Bounds<ScaledPixels>,
    /// The cached view: one id for its whole life.
    pub layer_id: u64,
    /// Rises each time the view paints again.
    pub generation: u64,
    /// The content, finished.
    pub scene: Arc<Scene>,
}

/// What a renderer asks of a whole scene, with its retained chunks counted in. [`Scene::finish`] works it out once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneSummary {
    /// Primitives on the scene, with those of its retained chunks counted as if they were on it.
    pub primitive_count: usize,
    /// Whether moving every primitive by whole device pixels, to draw the scene into a target of its own, moves
    /// its pixels and changes none of them. Paths, surfaces, groups, subpixel and transformed sprites, and the
    /// dither of a linear gradient are drawn through the window's own coordinates, so a scene with any is not.
    pub is_translation_invariant: bool,
    /// Whether the scene holds a [`Group`].
    pub has_groups: bool,
    /// Whether the scene holds a path.
    pub has_paths: bool,
    /// Whether the scene holds a sprite that moves by itself ([`SpriteAnimation`]).
    pub has_animations: bool,
    /// Whether one of them asks to be presented on every display tick.
    pub has_display_rate_animations: bool,
    /// Whether a group of the scene filters what is under it ([`GroupEffects::backdrop`]).
    pub has_backdrop_group: bool,
}

/// What a [`Group`] does to its content when it is put on the scene.
///
/// The content is painted into a surface of its own, then this is applied to that surface as a whole and the result
/// is composited over what is under it. That is what a browser does for `opacity` below one: two shapes that overlap
/// in a group show as one surface, which giving each shape the opacity cannot do.
#[derive(Clone, Debug, PartialEq)]

pub struct GroupEffects {
    /// The group's opacity, from 0 to 1.
    pub opacity: f32,
    /// A colour matrix in the form of CSS `filter` and SVG's `feColorMatrix`, row by row: each row of five numbers
    /// gives red, green, blue and alpha as the sum of the five times red, green, blue, alpha and 1, on straight
    /// (not premultiplied) colours in 0 to 1. `None` leaves the colours as they are.
    pub colour_matrix: Option<[f32; 20]>,
    /// The standard deviation of a Gaussian blur applied first, in logical pixels as given to
    /// [`Window::paint_group`](crate::Window::paint_group) and in device pixels in a [`Group`] on the scene. Zero is
    /// no blur. The group's `bounds` must hold the blur's reach, about three times this on every side.
    pub blur: f32,
    /// A shadow of the group's alpha, under the group, as the CSS `drop-shadow()` filter function makes one. It
    /// is the last thing done to the group: the group's own colour matrix and blur are not in it.
    pub drop_shadow: Option<DropShadow>,
    /// A filter of what is behind the group, in a box, drawn before the group: the CSS `backdrop-filter`.
    pub backdrop: Option<BackdropEffects>,
}

/// A blur and a colour matrix applied to what the target holds under a box, which then takes its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropEffects {
    /// The standard deviation of the blur, in logical pixels in [`Window::paint_group`](crate::Window::paint_group)
    /// and in device pixels in a [`Group`].
    pub blur: f32,
    /// A colour matrix as in [`GroupEffects::colour_matrix`], applied after the blur.
    pub colour_matrix: Option<[f32; 20]>,
    /// The box: `[x, y, width, height]` in the units of `blur`.
    pub rect: [f32; 4],
    /// The radii of its corners: top left, top right, bottom right, bottom left, in the same units.
    pub radii: [f32; 4],
}

/// The shadow of a group's shape: its alpha, moved by `offset`, blurred by `blur`, in one colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShadow {
    /// How far the shadow is moved, in logical pixels as given to
    /// [`Window::paint_group`](crate::Window::paint_group) and in device pixels in a [`Group`] on the scene.
    pub offset: (f32, f32),
    /// The standard deviation of the blur, in the same units.
    pub blur: f32,
    /// The colour of the shadow, straight (not premultiplied) red, green, blue and alpha in 0 to 1.
    pub colour: [f32; 4],
}

impl Default for GroupEffects {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            colour_matrix: None,
            blur: 0.0,
            drop_shadow: None,
            backdrop: None,
        }
    }
}

/// How a gradient continues outside its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientExtend {
    /// The end colours go on.
    Pad,
    /// The gradient starts again.
    Repeat,
    /// The gradient runs backwards and forwards.
    Reflect,
}

/// The shape of a gradient that GPUI's own two stop linear one is not: colours that run out from a point or round it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    /// Colours along the line from `start` to `end`, in gradient space: offset 0 is at `start` and 1 at `end`.
    Linear {
        /// Where offset 0 is.
        start: (f32, f32),
        /// Where offset 1 is.
        end: (f32, f32),
    },
    /// Colours at distances from `centre`, in the gradient's own space: the stop at 0 is `start_radius` away and the
    /// one at 1 is `end_radius` away.
    Radial {
        /// The centre, in gradient space.
        centre: (f32, f32),
        /// Where offset 0 is.
        start_radius: f32,
        /// Where offset 1 is.
        end_radius: f32,
    },
    /// Colours at angles round `centre`: offset 0 is `start_angle` and 1 is `end_angle`, in radians, clockwise
    /// from the direction of +x when y points down.
    Sweep {
        /// The centre, in gradient space.
        centre: (f32, f32),
        /// Where offset 0 is.
        start_angle: f32,
        /// Where offset 1 is.
        end_angle: f32,
    },
}

/// A gradient with any number of stops (up to 16) of a shape GPUI's own gradient does not have. It is painted by the
/// renderer's own pass, with the stops' colours interpolated on premultiplied colours as CSS does.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientFill {
    /// The shape.
    pub shape: GradientShape,
    /// How it goes on outside the range of its stops.
    pub extend: GradientExtend,
    /// The stops, in rising order of offset: where (0 to 1) and the straight red, green, blue and alpha.
    pub stops: Vec<(f32, [f32; 4])>,
    /// The affine map, `[a, b, c, d, e, f]` (`x' = a x + c y + e`, `y' = b x + d y + f`), from the window's
    /// coordinates (logical pixels in [`Window::paint_gradient_fill`](crate::Window::paint_gradient_fill), device
    /// pixels in a [`Group`]) to the gradient's space.
    pub inverse: [f32; 6],
}

/// Content that is painted apart and composited as one. The renderer paints `scene` into a surface the size of the
/// frame, applies `effects`, and draws the result over the area of `bounds`, cut to `content_mask`.
///
/// A platform that cannot do this flattens the group: its content is drawn in place with the opacity given to each
/// shape. That is [`Scene::flattened`].
#[derive(Clone)]
#[expect(missing_docs)]
pub struct Group {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub effects: GroupEffects,
    pub scene: Arc<Scene>,
    /// What shows of the group is its alpha times the alpha of this scene (CSS `mask-image`), as the renderer
    /// paints it into a surface of its own. `None` is no mask.
    pub mask: Option<Arc<Scene>>,
    /// A group with a fill has no scene: the renderer paints this gradient over its bounds in the scene's place.
    pub fill: Option<Arc<GradientFill>>,
    /// The shape of the box of `effects.backdrop`, a scene that paints it opaque, when its corners are round.
    pub backdrop_shape: Option<Arc<Scene>>,
}

#[expect(missing_docs)]
impl Scene {
    pub fn clear(&mut self) {
        self.paint_operations.clear();
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        self.groups.clear();
        self.retained_chunks.clear();
        self.covered = None;
        self.summary = SceneSummary::default();
    }

    /// The union of the clipped bounds of everything on the scene, `None` while it is empty.
    pub fn covered_bounds(&self) -> Option<Bounds<ScaledPixels>> {
        self.covered
    }

    fn cover(&mut self, bounds: Bounds<ScaledPixels>) {
        self.covered = Some(match self.covered {
            Some(covered) => covered.union(&bounds),
            None => bounds,
        });
    }

    /// What [`Scene::finish`] worked out. It is out of date while the scene is not finished.
    pub fn summary(&self) -> SceneSummary {
        self.summary
    }

    fn has_own_animations(&self) -> bool {
        self.monochrome_sprites.iter().any(|sprite| !sprite.animation.is_still())
    }

    fn summarize(&self) -> SceneSummary {
        let chunks = || self.retained_chunks.iter().map(|chunk| chunk.scene.summary);
        SceneSummary {
            primitive_count: self.quads.len()
                + self.shadows.len()
                + self.paths.len()
                + self.underlines.len()
                + self.monochrome_sprites.len()
                + self.subpixel_sprites.len()
                + self.polychrome_sprites.len()
                + chunks().map(|chunk| chunk.primitive_count).sum::<usize>(),
            // A sprite that moves is not the same pixels twice, so what holds one is never kept in a texture.
            is_translation_invariant: !self.has_own_animations()
                && self.paths.is_empty()
                && self.surfaces.is_empty()
                && self.groups.is_empty()
                && self.subpixel_sprites.is_empty()
                && self
                    .quads
                    .iter()
                    .all(|quad| quad.background.tag != crate::color::BackgroundTag::LinearGradient)
                && self
                    .monochrome_sprites
                    .iter()
                    .all(|sprite| sprite.transformation == TransformationMatrix::unit())
                && chunks().all(|chunk| chunk.is_translation_invariant),
            has_groups: !self.groups.is_empty() || chunks().any(|chunk| chunk.has_groups),
            has_paths: !self.paths.is_empty() || chunks().any(|chunk| chunk.has_paths),
            has_animations: self.has_own_animations() || chunks().any(|chunk| chunk.has_animations),
            has_display_rate_animations: self
                .monochrome_sprites
                .iter()
                .any(|sprite| sprite.animation.is_at_display_rate())
                || chunks().any(|chunk| chunk.has_display_rate_animations),
            has_backdrop_group: self
                .groups
                .iter()
                .any(|group| group.effects.backdrop.is_some())
                || chunks().any(|chunk| chunk.has_backdrop_group),
        }
    }

    pub fn len(&self) -> usize {
        self.paint_operations.len()
    }

    pub fn push_layer(&mut self, bounds: Bounds<ScaledPixels>) {
        let order = self.primitive_bounds.insert(bounds);
        self.layer_stack.push(order);
        self.paint_operations
            .push(PaintOperation::StartLayer(bounds));
    }

    pub fn pop_layer(&mut self) {
        self.layer_stack.pop();
        self.paint_operations.push(PaintOperation::EndLayer);
    }

    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        let mut primitive = primitive.into();
        let clipped_bounds = primitive
            .bounds()
            .intersect(&primitive.content_mask().bounds);

        if clipped_bounds.is_empty() {
            return;
        }
        self.cover(match &primitive {
            Primitive::Shadow(shadow) => {
                shadow.drawn_bounds().intersect(&shadow.content_mask.bounds)
            }
            _ => clipped_bounds,
        });

        let order = self
            .layer_stack
            .last()
            .copied()
            .unwrap_or_else(|| self.primitive_bounds.insert(clipped_bounds));
        match &mut primitive {
            Primitive::Shadow(shadow) => {
                shadow.order = order;
                self.shadows.push(*shadow);
            }
            Primitive::Quad(quad) => {
                quad.order = order;
                self.quads.push(*quad);
            }
            Primitive::Path(path) => {
                path.order = order;
                path.id = PathId(self.paths.len());
                self.paths.push(path.clone());
            }
            Primitive::Underline(underline) => {
                underline.order = order;
                self.underlines.push(*underline);
            }
            Primitive::MonochromeSprite(sprite) => {
                sprite.order = order;
                self.monochrome_sprites.push(*sprite);
            }
            Primitive::SubpixelSprite(sprite) => {
                sprite.order = order;
                self.subpixel_sprites.push(*sprite);
            }
            Primitive::PolychromeSprite(sprite) => {
                sprite.order = order;
                self.polychrome_sprites.push(*sprite);
            }
            Primitive::Surface(surface) => {
                surface.order = order;
                self.surfaces.push(surface.clone());
            }
        }
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
    }

    /// Puts the sprites of one run of text on the scene with one order for all of them: the one a primitive that
    /// covers the area they cover together would get. A sprite that its content mask cuts away whole is left out.
    ///
    /// An order that is higher than a sprite needs is not wrong, since what is painted later still lies over it.
    /// The run costs one insertion into the bounds tree, where a sprite at a time costs one each.
    pub fn insert_monochrome_run(&mut self, mut sprites: Vec<MonochromeSprite>) {
        let mut area: Option<Bounds<ScaledPixels>> = None;
        sprites.retain(|sprite| {
            let clipped = sprite.bounds.intersect(&sprite.content_mask.bounds);
            if clipped.is_empty() {
                return false;
            }
            area = Some(match area {
                Some(area) => area.union(&clipped),
                None => clipped,
            });
            true
        });
        let Some(area) = area else {
            return;
        };
        self.cover(area);
        let order = self
            .layer_stack
            .last()
            .copied()
            .unwrap_or_else(|| self.primitive_bounds.insert(area));
        for sprite in &mut sprites {
            sprite.order = order;
        }
        self.monochrome_sprites.extend_from_slice(&sprites);
        self.paint_operations
            .push(PaintOperation::MonochromeRun(sprites));
    }

    /// Puts a group on the scene at the current layer. The group's own scene must be finished.
    pub fn insert_group(&mut self, mut group: Group) {
        let clipped_bounds = group.bounds.intersect(&group.content_mask.bounds);
        if clipped_bounds.is_empty() {
            return;
        }
        self.cover(clipped_bounds);
        group.order = self
            .layer_stack
            .last()
            .copied()
            .unwrap_or_else(|| self.primitive_bounds.insert(clipped_bounds));
        self.groups.push(group.clone());
        self.paint_operations.push(PaintOperation::Group(group));
    }

    /// Puts a cached view's content on the scene. The chunk's scene must be finished.
    ///
    /// Inside a layer, where everything has one order, the content goes on primitive by primitive: as one chunk it
    /// would be drawn after every other primitive of the layer, whatever was painted first.
    pub fn insert_retained_chunk(&mut self, mut chunk: RetainedChunk) {
        if !self.layer_stack.is_empty() {
            self.replay(0..chunk.scene.len(), &chunk.scene);
            return;
        }
        self.cover(chunk.bounds);
        chunk.order = self.primitive_bounds.insert(chunk.bounds);
        self.retained_chunks.push(chunk.clone());
        self.paint_operations
            .push(PaintOperation::RetainedChunk(chunk));
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        for operation in &prev_scene.paint_operations[range] {
            match operation {
                PaintOperation::Group(group) => self.insert_group(group.clone()),
                PaintOperation::RetainedChunk(chunk) => self.insert_retained_chunk(chunk.clone()),
                PaintOperation::Primitive(primitive) => self.insert_primitive(primitive.clone()),
                PaintOperation::MonochromeRun(run) => self.insert_monochrome_run(run.clone()),
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
            }
        }
    }

    /// The scene with every group's content drawn in place, each shape with the group's opacity by itself. For a
    /// renderer that cannot composite a group. Two shapes of a group that overlap show through each other where a
    /// group would show one surface, and a colour matrix is left out. `None` when the scene has no group.
    pub fn flattened(&self) -> Option<Scene> {
        if !self.summary.has_groups {
            return None;
        }
        let mut flat = Scene::default();
        flat.replay_flat(self, 1.0);
        flat.finish();
        Some(flat)
    }

    fn replay_flat(&mut self, from: &Scene, opacity: f32) {
        for operation in &from.paint_operations {
            match operation {
                PaintOperation::Primitive(primitive) => {
                    self.insert_primitive(primitive.with_opacity(opacity));
                }
                PaintOperation::MonochromeRun(run) => {
                    let mut run = run.clone();
                    if opacity < 1.0 {
                        for sprite in &mut run {
                            sprite.color = sprite.color.opacity(opacity);
                        }
                    }
                    self.insert_monochrome_run(run);
                }
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
                PaintOperation::Group(group) => {
                    self.replay_flat(&group.scene, opacity * group.effects.opacity);
                }
                PaintOperation::RetainedChunk(chunk) => self.replay_flat(&chunk.scene, opacity),
            }
        }
    }

    pub fn finish(&mut self) {
        self.shadows.sort_by_key(|shadow| shadow.order);
        self.quads.sort_by_key(|quad| quad.order);
        self.paths.sort_by_key(|path| path.order);
        self.underlines.sort_by_key(|underline| underline.order);
        self.monochrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.subpixel_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.polychrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.surfaces.sort_by_key(|surface| surface.order);
        self.groups.sort_by_key(|group| group.order);
        self.retained_chunks.sort_by_key(|chunk| chunk.order);
        self.summary = self.summarize();
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        BatchIterator {
            shadows_start: 0,
            shadows_iter: self.shadows.iter().peekable(),
            quads_start: 0,
            quads_iter: self.quads.iter().peekable(),
            paths_start: 0,
            paths_iter: self.paths.iter().peekable(),
            underlines_start: 0,
            underlines_iter: self.underlines.iter().peekable(),
            monochrome_sprites_start: 0,
            monochrome_sprites_iter: self.monochrome_sprites.iter().peekable(),
            subpixel_sprites_start: 0,
            subpixel_sprites_iter: self.subpixel_sprites.iter().peekable(),
            polychrome_sprites_start: 0,
            polychrome_sprites_iter: self.polychrome_sprites.iter().peekable(),
            surfaces_start: 0,
            surfaces_iter: self.surfaces.iter().peekable(),
            groups_start: 0,
            groups_iter: self.groups.iter().peekable(),
            retained_chunks_start: 0,
            retained_chunks_iter: self.retained_chunks.iter().peekable(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Surface,
    Group,
    RetainedChunk,
}

pub(crate) enum PaintOperation {
    Primitive(Primitive),
    MonochromeRun(Vec<MonochromeSprite>),
    Group(Group),
    RetainedChunk(RetainedChunk),
    StartLayer(Bounds<ScaledPixels>),
    EndLayer,
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    Shadow(Shadow),
    Quad(Quad),
    Path(Path<ScaledPixels>),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
}

#[expect(missing_docs)]
impl Primitive {
    /// The primitive with its colours as opaque as `factor` of what they were.
    pub fn with_opacity(&self, factor: f32) -> Primitive {
        if factor >= 1.0 {
            return self.clone();
        }
        let mut primitive = self.clone();
        match &mut primitive {
            Primitive::Shadow(shadow) => shadow.color = shadow.color.opacity(factor),
            Primitive::Quad(quad) => {
                quad.background = quad.background.opacity(factor);
                quad.border_color = quad.border_color.opacity(factor);
            }
            Primitive::Path(path) => path.color = path.color.opacity(factor),
            Primitive::Underline(underline) => underline.color = underline.color.opacity(factor),
            Primitive::MonochromeSprite(sprite) => sprite.color = sprite.color.opacity(factor),
            Primitive::SubpixelSprite(sprite) => sprite.color = sprite.color.opacity(factor),
            Primitive::PolychromeSprite(sprite) => sprite.opacity *= factor,
            Primitive::Surface(_) => {}
        }
        primitive
    }

    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
        }
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
        }
    }
}

#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
struct BatchIterator<'a> {
    shadows_start: usize,
    shadows_iter: Peekable<slice::Iter<'a, Shadow>>,
    quads_start: usize,
    quads_iter: Peekable<slice::Iter<'a, Quad>>,
    paths_start: usize,
    paths_iter: Peekable<slice::Iter<'a, Path<ScaledPixels>>>,
    underlines_start: usize,
    underlines_iter: Peekable<slice::Iter<'a, Underline>>,
    monochrome_sprites_start: usize,
    monochrome_sprites_iter: Peekable<slice::Iter<'a, MonochromeSprite>>,
    subpixel_sprites_start: usize,
    subpixel_sprites_iter: Peekable<slice::Iter<'a, SubpixelSprite>>,
    polychrome_sprites_start: usize,
    polychrome_sprites_iter: Peekable<slice::Iter<'a, PolychromeSprite>>,
    surfaces_start: usize,
    surfaces_iter: Peekable<slice::Iter<'a, PaintSurface>>,
    groups_start: usize,
    groups_iter: Peekable<slice::Iter<'a, Group>>,
    retained_chunks_start: usize,
    retained_chunks_iter: Peekable<slice::Iter<'a, RetainedChunk>>,
}

impl<'a> Iterator for BatchIterator<'a> {
    type Item = PrimitiveBatch;

    fn next(&mut self) -> Option<Self::Item> {
        let mut orders_and_kinds = [
            (
                self.shadows_iter.peek().map(|s| s.order),
                PrimitiveKind::Shadow,
            ),
            (self.quads_iter.peek().map(|q| q.order), PrimitiveKind::Quad),
            (self.paths_iter.peek().map(|q| q.order), PrimitiveKind::Path),
            (
                self.underlines_iter.peek().map(|u| u.order),
                PrimitiveKind::Underline,
            ),
            (
                self.monochrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::MonochromeSprite,
            ),
            (
                self.subpixel_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::SubpixelSprite,
            ),
            (
                self.polychrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::PolychromeSprite,
            ),
            (
                self.surfaces_iter.peek().map(|s| s.order),
                PrimitiveKind::Surface,
            ),
            (
                self.groups_iter.peek().map(|g| g.order),
                PrimitiveKind::Group,
            ),
            (
                self.retained_chunks_iter.peek().map(|c| c.order),
                PrimitiveKind::RetainedChunk,
            ),
        ];
        orders_and_kinds.sort_by_key(|(order, kind)| (order.unwrap_or(u32::MAX), *kind));

        let first = orders_and_kinds[0];
        let second = orders_and_kinds[1];
        let (batch_kind, max_order_and_kind) = if first.0.is_some() {
            (first.1, (second.0.unwrap_or(u32::MAX), second.1))
        } else {
            return None;
        };

        match batch_kind {
            PrimitiveKind::Shadow => {
                let shadows_start = self.shadows_start;
                let mut shadows_end = shadows_start + 1;
                self.shadows_iter.next();
                while self
                    .shadows_iter
                    .next_if(|shadow| (shadow.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    shadows_end += 1;
                }
                self.shadows_start = shadows_end;
                Some(PrimitiveBatch::Shadows(shadows_start..shadows_end))
            }
            PrimitiveKind::Quad => {
                let quads_start = self.quads_start;
                let mut quads_end = quads_start + 1;
                self.quads_iter.next();
                while self
                    .quads_iter
                    .next_if(|quad| (quad.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    quads_end += 1;
                }
                self.quads_start = quads_end;
                Some(PrimitiveBatch::Quads(quads_start..quads_end))
            }
            PrimitiveKind::Path => {
                let paths_start = self.paths_start;
                let mut paths_end = paths_start + 1;
                self.paths_iter.next();
                while self
                    .paths_iter
                    .next_if(|path| (path.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    paths_end += 1;
                }
                self.paths_start = paths_end;
                Some(PrimitiveBatch::Paths(paths_start..paths_end))
            }
            PrimitiveKind::Underline => {
                let underlines_start = self.underlines_start;
                let mut underlines_end = underlines_start + 1;
                self.underlines_iter.next();
                while self
                    .underlines_iter
                    .next_if(|underline| (underline.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    underlines_end += 1;
                }
                self.underlines_start = underlines_end;
                Some(PrimitiveBatch::Underlines(underlines_start..underlines_end))
            }
            PrimitiveKind::MonochromeSprite => {
                let texture_id = self.monochrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.monochrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.monochrome_sprites_iter.next();
                while self
                    .monochrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.monochrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::MonochromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::SubpixelSprite => {
                let texture_id = self.subpixel_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.subpixel_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.subpixel_sprites_iter.next();
                while self
                    .subpixel_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.subpixel_sprites_start = sprites_end;
                Some(PrimitiveBatch::SubpixelSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::PolychromeSprite => {
                let texture_id = self.polychrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.polychrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.polychrome_sprites_iter.next();
                while self
                    .polychrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.polychrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::PolychromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::Surface => {
                let surfaces_start = self.surfaces_start;
                let mut surfaces_end = surfaces_start + 1;
                self.surfaces_iter.next();
                while self
                    .surfaces_iter
                    .next_if(|surface| (surface.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    surfaces_end += 1;
                }
                self.surfaces_start = surfaces_end;
                Some(PrimitiveBatch::Surfaces(surfaces_start..surfaces_end))
            }
            PrimitiveKind::Group => {
                let groups_start = self.groups_start;
                let mut groups_end = groups_start + 1;
                self.groups_iter.next();
                while self
                    .groups_iter
                    .next_if(|group| (group.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    groups_end += 1;
                }
                self.groups_start = groups_end;
                Some(PrimitiveBatch::Groups(groups_start..groups_end))
            }
            PrimitiveKind::RetainedChunk => {
                let chunks_start = self.retained_chunks_start;
                let mut chunks_end = chunks_start + 1;
                self.retained_chunks_iter.next();
                while self
                    .retained_chunks_iter
                    .next_if(|chunk| (chunk.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    chunks_end += 1;
                }
                self.retained_chunks_start = chunks_end;
                Some(PrimitiveBatch::RetainedChunks(chunks_start..chunks_end))
            }
        }
    }
}

#[derive(Debug)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
#[allow(missing_docs)]
pub enum PrimitiveBatch {
    Shadows(Range<usize>),
    Quads(Range<usize>),
    Paths(Range<usize>),
    Underlines(Range<usize>),
    MonochromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    SubpixelSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    PolychromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    Surfaces(Range<usize>),
    /// Groups of one order, in `Scene::groups`: each is painted apart and composited.
    Groups(Range<usize>),
    /// Retained chunks of one order, in `Scene::retained_chunks`: each one's scene is drawn whole, in turn.
    RetainedChunks(Range<usize>),
}

impl PrimitiveBatch {
    #[expect(missing_docs)]
    pub fn label(&self) -> String {
        match self {
            Self::Shadows(range) => format!("shadows ({})", range.len()),
            Self::Quads(range) => format!("quads ({})", range.len()),
            Self::Paths(range) => format!("paths ({})", range.len()),
            Self::Underlines(range) => format!("underlines ({})", range.len()),
            Self::MonochromeSprites { texture_id, range } => {
                format!(
                    "monochrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::SubpixelSprites { texture_id, range } => {
                format!(
                    "subpixel sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::PolychromeSprites { texture_id, range } => {
                format!(
                    "polychrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::Surfaces(range) => format!("surfaces ({})", range.len()),
            Self::Groups(range) => format!("groups ({})", range.len()),
            Self::RetainedChunks(range) => format!("retained chunks ({})", range.len()),
        }
    }
}

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Quad {
    pub order: DrawOrder,
    pub border_style: BorderStyle,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub corner_radii: Corners<ScaledPixels>,
    pub border_widths: Edges<ScaledPixels>,
}

impl From<Quad> for Primitive {
    fn from(quad: Quad) -> Self {
        Primitive::Quad(quad)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Underline {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub thickness: ScaledPixels,
    pub wavy: PaddedBool32,
}

impl From<Underline> for Primitive {
    fn from(underline: Underline) -> Self {
        Primitive::Underline(underline)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Shadow {
    pub order: DrawOrder,
    pub blur_radius: ScaledPixels,
    pub bounds: Bounds<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub element_bounds: Bounds<ScaledPixels>,
    pub element_corner_radii: Corners<ScaledPixels>,
    /// 0 = drop shadow (rendered outside the element), 1 = inset shadow (rendered inside).
    pub inset: u32,
    pub pad: u32, // align to 8 bytes
}

impl Shadow {
    /// What the shaders draw for the shadow, before its content mask: an inset shadow fills its element, and a
    /// drop shadow blurs out to three radii past its bounds.
    pub fn drawn_bounds(&self) -> Bounds<ScaledPixels> {
        if self.inset != 0 {
            self.element_bounds
        } else {
            self.bounds.dilate(self.blur_radius * 3.0)
        }
    }
}

impl From<Shadow> for Primitive {
    fn from(shadow: Shadow) -> Self {
        Primitive::Shadow(shadow)
    }
}

/// The style of a border.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[repr(C)]
pub enum BorderStyle {
    /// A solid border.
    #[default]
    Solid = 0,
    /// A dashed border.
    Dashed = 1,
}

/// A data type representing a 2 dimensional transformation that can be applied to an element.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TransformationMatrix {
    /// 2x2 matrix containing rotation and scale,
    /// stored row-major
    pub rotation_scale: [[f32; 2]; 2],
    /// translation vector
    pub translation: [f32; 2],
}

impl Eq for TransformationMatrix {}

impl TransformationMatrix {
    /// The unit matrix, has no effect.
    pub fn unit() -> Self {
        Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [0.0, 0.0],
        }
    }

    /// Move the origin by a given point
    pub fn translate(mut self, point: Point<ScaledPixels>) -> Self {
        self.compose(Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [point.x.0, point.y.0],
        })
    }

    /// Clockwise rotation in radians around the origin
    pub fn rotate(self, angle: Radians) -> Self {
        self.compose(Self {
            rotation_scale: [
                [angle.0.cos(), -angle.0.sin()],
                [angle.0.sin(), angle.0.cos()],
            ],
            translation: [0.0, 0.0],
        })
    }

    /// Scale around the origin
    pub fn scale(self, size: Size<f32>) -> Self {
        self.compose(Self {
            rotation_scale: [[size.width, 0.0], [0.0, size.height]],
            translation: [0.0, 0.0],
        })
    }

    /// Perform matrix multiplication with another transformation
    /// to produce a new transformation that is the result of
    /// applying both transformations: first, `other`, then `self`.
    #[inline]
    pub fn compose(self, other: TransformationMatrix) -> TransformationMatrix {
        if other == Self::unit() {
            return self;
        }
        // Perform matrix multiplication
        TransformationMatrix {
            rotation_scale: [
                [
                    self.rotation_scale[0][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][0],
                    self.rotation_scale[0][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][1],
                ],
                [
                    self.rotation_scale[1][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][0],
                    self.rotation_scale[1][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][1],
                ],
            ],
            translation: [
                self.translation[0]
                    + self.rotation_scale[0][0] * other.translation[0]
                    + self.rotation_scale[0][1] * other.translation[1],
                self.translation[1]
                    + self.rotation_scale[1][0] * other.translation[0]
                    + self.rotation_scale[1][1] * other.translation[1],
            ],
        }
    }

    /// Apply transformation to a point, mainly useful for debugging
    pub fn apply(&self, point: Point<Pixels>) -> Point<Pixels> {
        let input = [point.x.0, point.y.0];
        let mut output = self.translation;
        for (i, output_cell) in output.iter_mut().enumerate() {
            for (k, input_cell) in input.iter().enumerate() {
                *output_cell += self.rotation_scale[i][k] * *input_cell;
            }
        }
        Point::new(output[0].into(), output[1].into())
    }
}

impl Default for TransformationMatrix {
    fn default() -> Self {
        Self::unit()
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct MonochromeSprite {
    pub order: DrawOrder,
    pub animation: SpriteAnimation,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub tile: AtlasTile,
    pub transformation: TransformationMatrix,
}

impl From<MonochromeSprite> for Primitive {
    fn from(sprite: MonochromeSprite) -> Self {
        Primitive::MonochromeSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct SubpixelSprite {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub tile: AtlasTile,
    pub transformation: TransformationMatrix,
}

impl From<SubpixelSprite> for Primitive {
    fn from(sprite: SubpixelSprite) -> Self {
        Primitive::SubpixelSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PolychromeSprite {
    pub order: DrawOrder,
    pub pad: u32,
    pub grayscale: PaddedBool32,
    pub opacity: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub tile: AtlasTile,
}

impl From<PolychromeSprite> for Primitive {
    fn from(sprite: PolychromeSprite) -> Self {
        Primitive::PolychromeSprite(sprite)
    }
}

#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct PaintSurface {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    #[cfg(target_os = "macos")]
    pub image_buffer: core_video::pixel_buffer::CVPixelBuffer,
}

impl From<PaintSurface> for Primitive {
    fn from(surface: PaintSurface) -> Self {
        Primitive::Surface(surface)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs)]
pub struct PathId(pub usize);

/// A line made up of a series of vertices and control points.
#[derive(Clone, Debug)]
#[expect(missing_docs)]
pub struct Path<P: Clone + Debug + Default + PartialEq> {
    pub id: PathId,
    pub order: DrawOrder,
    pub bounds: Bounds<P>,
    pub content_mask: ContentMask<P>,
    pub vertices: Vec<PathVertex<P>>,
    pub color: Background,
    start: Point<P>,
    current: Point<P>,
    contour_count: usize,
}

impl Path<Pixels> {
    /// Create a new path with the given starting point.
    pub fn new(start: Point<Pixels>) -> Self {
        Self {
            id: PathId(0),
            order: DrawOrder::default(),
            vertices: Vec::new(),
            start,
            current: start,
            bounds: Bounds {
                origin: start,
                size: Default::default(),
            },
            content_mask: Default::default(),
            color: Default::default(),
            contour_count: 0,
        }
    }

    /// Scale this path by the given factor.
    pub fn scale(&self, factor: f32) -> Path<ScaledPixels> {
        Path {
            id: self.id,
            order: self.order,
            bounds: self.bounds.scale(factor),
            content_mask: self.content_mask.scale(factor),
            vertices: self
                .vertices
                .iter()
                .map(|vertex| vertex.scale(factor))
                .collect(),
            start: self.start.map(|start| start.scale(factor)),
            current: self.current.scale(factor),
            contour_count: self.contour_count,
            color: self.color,
        }
    }

    /// Move the start, current point to the given point.
    pub fn move_to(&mut self, to: Point<Pixels>) {
        self.contour_count += 1;
        self.start = to;
        self.current = to;
    }

    /// Draw a straight line from the current point to the given point.
    pub fn line_to(&mut self, to: Point<Pixels>) {
        self.contour_count += 1;
        if self.contour_count > 1 {
            self.push_triangle(
                (self.start, self.current, to),
                (point(0., 1.), point(0., 1.), point(0., 1.)),
            );
        }
        self.current = to;
    }

    /// Draw a curve from the current point to the given point, using the given control point.
    pub fn curve_to(&mut self, to: Point<Pixels>, ctrl: Point<Pixels>) {
        self.contour_count += 1;
        if self.contour_count > 1 {
            self.push_triangle(
                (self.start, self.current, to),
                (point(0., 1.), point(0., 1.), point(0., 1.)),
            );
        }

        self.push_triangle(
            (self.current, ctrl, to),
            (point(0., 0.), point(0.5, 0.), point(1., 1.)),
        );
        self.current = to;
    }

    /// Push a triangle to the Path.
    pub fn push_triangle(
        &mut self,
        xy: (Point<Pixels>, Point<Pixels>, Point<Pixels>),
        st: (Point<f32>, Point<f32>, Point<f32>),
    ) {
        self.bounds = self
            .bounds
            .union(&Bounds {
                origin: xy.0,
                size: Default::default(),
            })
            .union(&Bounds {
                origin: xy.1,
                size: Default::default(),
            })
            .union(&Bounds {
                origin: xy.2,
                size: Default::default(),
            });

        self.vertices.push(PathVertex {
            xy_position: xy.0,
            st_position: st.0,
            content_mask: Default::default(),
        });
        self.vertices.push(PathVertex {
            xy_position: xy.1,
            st_position: st.1,
            content_mask: Default::default(),
        });
        self.vertices.push(PathVertex {
            xy_position: xy.2,
            st_position: st.2,
            content_mask: Default::default(),
        });
    }
}

impl<T> Path<T>
where
    T: Clone + Debug + Default + PartialEq + PartialOrd + Add<T, Output = T> + Sub<Output = T>,
{
    #[allow(unused)]
    #[expect(missing_docs)]
    pub fn clipped_bounds(&self) -> Bounds<T> {
        self.bounds.intersect(&self.content_mask.bounds)
    }
}

impl From<Path<ScaledPixels>> for Primitive {
    fn from(path: Path<ScaledPixels>) -> Self {
        Primitive::Path(path)
    }
}

#[derive(Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathVertex<P: Clone + Debug + Default + PartialEq> {
    pub xy_position: Point<P>,
    pub st_position: Point<f32>,
    pub content_mask: ContentMask<P>,
}

#[expect(missing_docs)]
impl PathVertex<Pixels> {
    pub fn scale(&self, factor: f32) -> PathVertex<ScaledPixels> {
        PathVertex {
            xy_position: self.xy_position.scale(factor),
            st_position: self.st_position,
            content_mask: self.content_mask.scale(factor),
        }
    }
}
