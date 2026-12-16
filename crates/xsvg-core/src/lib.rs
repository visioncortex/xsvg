//! Shared, pure-Rust types for the xsvg engine, plus the document compiler.
//!
//! This crate must stay free of platform/JS/web dependencies so it compiles
//! identically for native and `wasm32` targets (see Plan.md §1, "Core invariant").
//! The `compile` module is the xsvg → plain-SVG compiler over these primitives; its
//! platform seams (`Measurer`/`Shaper`/`GlyphOutliner`) are backed by `xsvg-wasm`
//! (browser) or `xsvg-cli` (native).

pub mod boolean;
pub mod filter;
pub mod offset;
pub mod spline;
pub mod text;
pub mod vstroke;
pub mod warp;

// The document compiler: parse xsvg/SVG, run the lowering passes, emit plain SVG. Behind
// the `compile` feature — off by default, since it is the only thing that needs an XML
// parser; without it, xsvg-core is the geometry/text/gradient primitives alone. xsvg-wasm
// and xsvg-cli enable it, and the tests get it through the self dev-dependency in
// Cargo.toml. Kept a private module — only its entry points are re-exported (the emit_*
// internals stay here).
#[cfg(feature = "compile")]
mod compile;
#[cfg(any(test, feature = "test-doubles"))]
pub mod test_doubles;

pub use boolean::*;
#[cfg(feature = "compile")]
pub use compile::{
    caret_stops_impl, compile_fragment_impl, compile_fragment_keyed_impl,
    compile_fragment_linked_impl, compile_fragment_linked_keyed_impl,
    compile_fragment_platform_impl, compile_fragment_spans_linked_keyed_impl,
    compile_fragment_spans_platform_impl, compile_impl, compile_keyed_impl, compile_linked_impl,
    compile_linked_keyed_impl, compile_platform_impl, compile_unit_linked_keyed_impl,
    compile_unit_platform_impl, compile_with, dependents_impl, dependents_multi_impl,
    extract_artboards, fragment_range_impl, measure_textbox_impl, node_spans_impl,
    text_layout_impl, trim_svg_definitions, trim_xsvg_definitions, unit_dependents_impl,
    unit_range_impl, CaretStop, CaretStops, CompileSession, EditSpan, FittedMesh, Host, MeshCache,
    MeshFits, MeshKey, MeshSwatch, NoKeys, NoMeshCache, NoResolver, NodeKeys, Options, Platform,
    Resolver, StopRun, TextLayout, TextLayoutLine, TextLayoutPara, TextboxSize, UnitSpan,
};
// Document queries (xsvg-kit docs/Queries.md): what the compiler does with a node,
// asked of a session's parse.
#[cfg(feature = "compile")]
pub use compile::{
    arcs_to_cubics, boolean_operands_impl, run_support, to_path_impl, to_spline_impl, Block,
    BlockKind, BooleanOperand, BooleanOperands, CornerInfo, CornerStyle, ParsedDocument,
    PieceBorder, Resolved, RunSupport, Source, TextPiece, ThemeTokens, ToPathError,
};
// The plugin seam (docs/Extensibility.md): loadable geometry generators. Hosts
// implement `GeneratorHost`; the core never loads or runs anything itself.
#[cfg(feature = "compile")]
// The compiler describing its own elements (docs/Extensibility.md §11), in the
// same shape a plugin's manifest takes.
#[cfg(feature = "compile")]
pub use compile::elements::{built_in_elements, describe_impl};
#[cfg(feature = "compile")]
pub use compile::plugin::{
    imports_impl, ChildFragment, ChildMode, ElementInfo, GenRequest, GenResult, GeneratorHost,
    Import, ImportTable, InputMode, NoGenerators,
};
pub use filter::*;
pub use offset::*;
pub use text::*;
pub use vstroke::{
    vstroke_outline_svg_path, vstroke_polyline, vstroke_svg_path, VCap, VJoin, VStrokeStyle,
};
pub use warp::*;
#[cfg(feature = "compile")]
pub use xsvg_schema::{ElementSpec, ParamKind, ParamSpec};

// Geometry re-export: kurbo is the crate-wide geometry currency (Plan.md §1), so
// downstream crates use the same types without a direct dependency.
pub use kurbo;

// Mesh-gradient engine (Pillar 3): mesh rasterization, color-field fitting, and
// the texel-aligned tiny-PNG serialization — extracted from vtracer into the
// workspace `xsvg-gradient` crate and re-exported as `gradient`, the same way as kurbo.
pub use xsvg_gradient as gradient;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QualityProfile {
    /// Coarse tolerances; eager rasterization.
    Fast,
    /// Sensible middle ground.
    #[default]
    Balanced,
    /// Tight tolerances; vector-exact where possible.
    Highest,
    /// Rasterize hard cases to an embedded image.
    Raster,
}

impl QualityProfile {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "fast" => Self::Fast,
            "highest" => Self::Highest,
            "raster" => Self::Raster,
            _ => Self::Balanced,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Highest => "highest",
            Self::Raster => "raster",
        }
    }

    /// The geometry-bake tolerance (§7.1) in user units: the Hausdorff bound for
    /// curve flattening and for the adaptive subdivision of mapped segments — the
    /// graded quality knob for **shape** geometry. (Balanced sits at 0.1: a
    /// stroked circle edge at 0.25 showed faint visible faceting.)
    pub fn tolerance(self) -> f64 {
        match self {
            Self::Fast => 1.0,
            Self::Balanced => 0.1,
            Self::Highest | Self::Raster => 0.02,
        }
    }

    /// The bake tolerance for **glyph** geometry (§6.13): letterforms are judged
    /// at reading distance, so text bakes much tighter than shapes. These values
    /// are visually validated (pixel parity with dense uniform sampling) — they
    /// are pinned independently of [`Self::tolerance`] so shape tuning cannot
    /// silently change text quality.
    pub fn text_tolerance(self) -> f64 {
        match self {
            Self::Fast => 0.1,
            Self::Balanced => 0.025,
            Self::Highest | Self::Raster => 0.005,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_and_unknown() {
        assert_eq!(QualityProfile::parse("FAST"), QualityProfile::Fast);
        assert_eq!(QualityProfile::parse("  Highest "), QualityProfile::Highest);
        assert_eq!(QualityProfile::parse("nonsense"), QualityProfile::Balanced);
        assert_eq!(QualityProfile::default(), QualityProfile::Balanced);
    }
}
