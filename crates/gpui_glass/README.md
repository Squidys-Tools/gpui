# gpui_glass

Liquid glass for [GPUI](https://github.com/zed-industries/gpui) apps on Windows and Linux. All of it is in this crate
and in `gpui::Glass`, which it re-exports. It was made for [Breve](https://github.com/squidys-tools/breve), and this
fork of GPUI is where it is kept up to date.

There are two kinds, and they work together:

- **`Glass`** is an element. It bends what the window has already drawn under it, so it suits a switch's knob, a
  highlight that glides over a list, or a magnifier. It takes any shape.
- **`DesktopGlass`** is the glass behind a whole window. It bends and blurs what is on the desktop there, in a rounded
  shape, or cut to any other.

On top of them are the pieces Breve is built from: one [look](#the-look) for all of it, [shapes](#any-shape), [controls](#controls) that turn
to glass while they are held, and [motion and shapes](#motion-and-shapes) to make your own.

## Using it

Every GPUI crate has to come from the same commit, so patch them together with `gpui_glass`:

```toml
[dependencies]
gpui = "0.3.0"
gpui_platform = { version = "0.3.0", features = ["wayland", "x11"] }
gpui_glass = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }

[patch.crates-io]
gpui = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }
gpui_platform = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }
```

The newest commit is the head of the `breve` branch. Pin a commit and not the branch, which is rebased when GPUI is
updated.

A drop of glass over a window's own content is one child, laid after what it bends:

```rust
div().relative().size(px(76.0)).child(look().glass().magnify(1.4))
```

Glass behind a window is made as the window opens, then shaped from a task each time the window moves or changes size:

```rust
let glass = DesktopGlass::new(window, Kind::Live, place, cx)?.with_panel_lens(reach, false, cx);
glass.shape().set(origin, size, scale, outline, Bar::default(), true);
```

The window needs `WindowBackgroundAppearance::Transparent`, and paints its own tint over the glass.
[`examples/panel.rs`](examples/panel.rs) has both kinds in one window, with controls that change the look as you watch:

```sh
cargo run -p gpui_glass --example panel
```

## The look

Every glass in an app follows one `Look`. Start from `Look::CLEAR` (the default) or `Look::FROSTED` and change what you
like:

```rust
set_look(Look {
    finish: Finish { bend: 0.7, light: 1.3, ..Finish::MADE },
    ..Look::CLEAR
});
```

| | what it changes | clear | frosted |
|---|---|---|---|
| `blur.window`, `blur.panel`, `blur.capsule` | the blur behind a window, a panel and a `Bar`, in logical pixels | 4, 2, 0.7 | 12, 12, 6 |
| `finish.bend` | how far edges bend what is behind them, up to 1.4 | 1 | 1 |
| `finish.fringe` | how much colours split at the edges | 1 | 1 |
| `finish.light` | how lit the rim is | 1 | 1 |
| `finish.shade` | how much the glass darkens, its shadow too | 1 | 1 |
| `finish.color` | how vivid colours behind it are | 1 | 1 |
| `density` | how much closer to opaque `Look::tint` takes a tint | 0 | 0.35 |
| `drop_tint`, `drop_frost` | a held knob's tint, and how much it blurs | faint white, 0 | faint white, 1 |

A finish is a share of how the glass is made: 1 is that, 0 is none of it, and 2 is the most.

- Paint a window's tint with `look().tint(color)`, so that it gets denser when the glass is frosted.
- Make a `Glass` with `look().glass()`, or `look().drop()` for one that is held. `Glass::default()` ignores the look.
- After `set_look`, shape each `DesktopGlass` again and redraw the window. Windows' host backdrop, which is only a
  fallback, keeps its own blur, and the vividness it was made with.

## Any shape

A `Form` is a shape for either kind of glass: `circle`, `ellipse`, `rectangle`, `squircle`, `polygon`, `star`, `flower`,
`heart` and `drop`, or your own points, as a smooth curve (`Form::through`) or with rounded corners (`Form::rounded`).

```rust
let heart = Form::heart(120.0);
// Over the window's own content, in an element of heart.size().
div().relative().size(..).child(heart.glass().magnify(1.3))
// Behind the window: its glass cut to the shape, and the tint to match.
glass.shape().set_cut(Some(heart.clone().into()), cx);
div().size_full().child(heart.face(look().tint(rgba(0x00000040))))
```

An edge has at most 64 points, and turns sharply only where the shape does. Only a panel's lens can be cut, so check
`can_cut` first and draw something plainer without it. On Windows, call `ready_cuts` early: it compiles the shader ahead
of the first cut window. [`examples/shapes.rs`](examples/shapes.rs) shows them all.

## Controls

`gpui_glass::controls` has a `switch`, a `slider` and a `picker`, whose knobs melt into glass while they are held, stretch
as they are dragged and settle with a wobble. They keep their own motion, and hold still at rest:

```rust
switch("wifi", self.wifi, move |on, window, cx| { /* save it */ })
```

They are drawn for a dark background. To make another control, `Knob` is the motion and `knob` draws it; a row that
flips its switch wherever it is clicked can hold a `Flip` and draw `switch_face`.

## Motion and shapes

- `glide::Glide` moves a highlight between places. Its leading edge runs ahead, so it stretches as it goes.
- `petals::Wedge` is a radial menu's petal, and `petals::flowing` the drop that flows into it from the middle. Give the
  points to `Glass::outline` and to `petals::fill`, and the glass and its colour have the same curve.
- `Petals` is another `Cut` of the glass behind a window: the petals themselves, joining like droplets.

## Where it works

| | `Glass` | `DesktopGlass` |
|---|---|---|
| Windows 11 | yes | yes, and it can follow what moves behind it |
| Windows 10 | yes | no, `DesktopGlass::new` fails |
| Sway, Hyprland, COSMIC, KDE | yes | yes, from one reading of the screen as the window opens; or the compositor's own live blur where it has one |
| GNOME, X11 | yes | no, `is_bare` says so and the window should draw a denser tint |
| macOS | draws nothing | the crate is empty |

On KDE, KWin lets an app read the screen only when its installed `.desktop` file has
`X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2`.

## License

This crate is MIT. GPUI is Apache-2.0. Bending inward from the edge is
[gpui-vitra](https://github.com/kannagi0303/gpui-vitra)'s idea (MIT).
