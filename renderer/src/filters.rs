//! A CPU evaluator for the filter graphs Blitz builds for `backdrop-filter`, following the
//! SVG Filter Effects reference algorithms. All primitives work on premultiplied sRGB.

use anyrender::Filter;
use anyrender::filters::color_transformation::ColorMatrix;
use anyrender::filters::composite::CompositeOperator;
use anyrender::filters::convolution::ConvolutionKernel;
use anyrender::filters::displacement::ColorChannel;
use anyrender::filters::lighting::{LightSource, SpecularLightingFilter};
use anyrender::filters::turbulence::{TurbulenceFilter, TurbulenceType};
use anyrender::filters::{EdgeMode, FilterEffect, FilterInput, FilterSource};
use std::collections::HashMap;

/// A premultiplied RGBA image with one `[r, g, b, a]` per pixel.
#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 4]>,
}

impl Image {
    fn blank(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; width * height],
        }
    }

    fn at(&self, x: isize, y: isize, edge: EdgeMode) -> [f32; 4] {
        let (w, h) = (self.width as isize, self.height as isize);
        let (x, y) = match edge {
            EdgeMode::None if x < 0 || y < 0 || x >= w || y >= h => return [0.0; 4],
            EdgeMode::Wrap => (x.rem_euclid(w), y.rem_euclid(h)),
            EdgeMode::Mirror => (mirror(x, w), mirror(y, h)),
            _ => (x.clamp(0, w - 1), y.clamp(0, h - 1)),
        };
        self.pixels[(y * w + x) as usize]
    }

    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as isize, y0 as isize);
        let p = |dx, dy| self.at(x0 + dx, y0 + dy, EdgeMode::Duplicate);
        let (a, b, c, d) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }

    pub fn to_rgba8(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
            .collect()
    }
}

/// Fill an image row by row across all cores.
fn par_rows(width: usize, height: usize, row: impl Fn(usize, &mut [[f32; 4]]) + Sync) -> Image {
    let mut out = Image::blank(width, height);
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .max(1);
    let rows_per = height.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk, rows) in out.pixels.chunks_mut(rows_per * width.max(1)).enumerate() {
            let row = &row;
            scope.spawn(move || {
                for (i, line) in rows.chunks_mut(width.max(1)).enumerate() {
                    row(chunk * rows_per + i, line);
                }
            });
        }
    });
    out
}

fn transpose(image: &Image) -> Image {
    par_rows(image.height, image.width, |x, line| {
        for (y, p) in line.iter_mut().enumerate() {
            *p = image.pixels[y * image.width + x];
        }
    })
}

fn mirror(v: isize, n: isize) -> isize {
    let period = 2 * n;
    let m = v.rem_euclid(period);
    if m < n { m } else { period - 1 - m }
}

fn unpremultiply(p: [f32; 4]) -> [f32; 4] {
    if p[3] <= 0.0 {
        [0.0; 4]
    } else {
        [p[0] / p[3], p[1] / p[3], p[2] / p[3], p[3]]
    }
}

fn premultiply(p: [f32; 4]) -> [f32; 4] {
    let a = p[3].clamp(0.0, 1.0);
    [
        p[0].clamp(0.0, 1.0) * a,
        p[1].clamp(0.0, 1.0) * a,
        p[2].clamp(0.0, 1.0) * a,
        a,
    ]
}

/// Where the image sits: device pixel `(x, y)` of the image is at `origin + (x, y)` in device
/// space, and `scale` device pixels make one CSS pixel. `local` is the element's top-left in
/// device space, the origin of the filter's user space.
pub struct Placement {
    pub origin: (f32, f32),
    pub local: (f32, f32),
    pub scale: f32,
}

pub fn evaluate(filter: &Filter, source: &Image, place: &Placement) -> Image {
    use std::rc::Rc;
    let source = Rc::new(source.clone());
    let mut results: HashMap<u16, Rc<Image>> = HashMap::new();
    let mut last: Option<u16> = None;
    let profile = std::env::var("FILTER_TIMES").is_ok();
    for (index, node) in filter.nodes().iter().enumerate() {
        let started = std::time::Instant::now();
        let input = |which: &Option<FilterInput>| -> Rc<Image> {
            match which {
                Some(FilterInput::Result(id)) => results
                    .get(&id.0)
                    .cloned()
                    .unwrap_or_else(|| source.clone()),
                Some(FilterInput::Source(FilterSource::SourceAlpha)) => Rc::new(Image {
                    pixels: source
                        .pixels
                        .iter()
                        .map(|p| [0.0, 0.0, 0.0, p[3]])
                        .collect(),
                    width: source.width,
                    height: source.height,
                }),
                Some(FilterInput::Source(_)) => source.clone(),
                None => last
                    .and_then(|id| results.get(&id).cloned())
                    .unwrap_or_else(|| source.clone()),
            }
        };
        let primary = || input(&node.inputs.primary);
        let out = match &node.effect {
            FilterEffect::Flood(color) => {
                let [r, g, b, a] = color.components;
                Image {
                    pixels: vec![premultiply([r, g, b, a]); source.width * source.height],
                    width: source.width,
                    height: source.height,
                }
            }
            FilterEffect::GaussianBlur(blur) => gaussian(
                &primary(),
                blur.std_deviation_x * place.scale,
                blur.std_deviation_y * place.scale,
                blur.edge_mode,
            ),
            FilterEffect::ColorMatrix(matrix) => color_matrix(&primary(), matrix),
            FilterEffect::Offset(by) => {
                let shared = primary();
                let image: &Image = &shared;
                let (dx, dy) = (
                    (by.x as f32 * place.scale).round() as isize,
                    (by.y as f32 * place.scale).round() as isize,
                );
                par_rows(image.width, image.height, |y, line| {
                    for (x, out) in line.iter_mut().enumerate() {
                        *out = image.at(x as isize - dx, y as isize - dy, EdgeMode::None);
                    }
                })
            }
            FilterEffect::Composite(operator) => {
                composite(&primary(), &input(&node.inputs.secondary), operator)
            }
            FilterEffect::ConvolveMatrix(kernel) => convolve(&primary(), kernel),
            FilterEffect::Turbulence(turbulence) => {
                noise(source.width, source.height, turbulence, place)
            }
            FilterEffect::DisplacementMap(map) => displace(
                &primary(),
                &input(&node.inputs.secondary),
                map.scale * place.scale,
                map.x_channel,
                map.y_channel,
            ),
            FilterEffect::SpecularLighting(lighting) => specular(&primary(), lighting, place),
            _ => (*primary()).clone(),
        };
        if profile {
            eprintln!(
                "  {:?} {}x{} {:?}",
                std::mem::discriminant(&node.effect),
                out.width,
                out.height,
                started.elapsed()
            );
        }
        results.insert(index as u16, Rc::new(out));
        last = Some(index as u16);
    }
    match last.and_then(|id| results.remove(&id)) {
        Some(result) => Rc::try_unwrap(result).unwrap_or_else(|shared| (*shared).clone()),
        None => (*source).clone(),
    }
}

/// Three box blurs per axis approximate a gaussian, as the Filter Effects spec allows.
fn gaussian(image: &Image, sx: f32, sy: f32, edge: EdgeMode) -> Image {
    let mut out = image.clone();
    for (sigma, horizontal) in [(sx, true), (sy, false)] {
        if sigma <= 0.0 {
            continue;
        }
        let d = (sigma * 3.0 * (2.0 * std::f32::consts::PI).sqrt() / 4.0 + 0.5)
            .floor()
            .max(1.0) as isize;
        if !horizontal {
            out = transpose(&out);
        }
        for pass in 0..3 {
            let (back, ahead) = if d % 2 == 1 {
                (d / 2, d / 2)
            } else if pass == 0 {
                (d / 2, d / 2 - 1)
            } else if pass == 1 {
                (d / 2 - 1, d / 2)
            } else {
                (d / 2, d / 2)
            };
            out = box_rows(&out, back, ahead, edge);
        }
        if !horizontal {
            out = transpose(&out);
        }
    }
    out
}

/// A box blur along each row, as a sliding sum.
fn box_rows(image: &Image, back: isize, ahead: isize, edge: EdgeMode) -> Image {
    let w = image.width as isize;
    let size = (back + ahead + 1) as f32;
    par_rows(image.width, image.height, |y, line| {
        let row = &image.pixels[y * image.width..(y + 1) * image.width];
        let at = |i: isize| -> [f32; 4] {
            if (0..w).contains(&i) {
                return row[i as usize];
            }
            match edge {
                EdgeMode::None => [0.0; 4],
                EdgeMode::Wrap => row[i.rem_euclid(w) as usize],
                EdgeMode::Mirror => row[mirror(i, w) as usize],
                EdgeMode::Duplicate => row[i.clamp(0, w - 1) as usize],
            }
        };
        let mut sum = [0.0f32; 4];
        for i in -back..=ahead {
            let p = at(i);
            for c in 0..4 {
                sum[c] += p[c];
            }
        }
        for (i, out) in line.iter_mut().enumerate() {
            *out = sum.map(|v| v / size);
            let i = i as isize;
            let (add, remove) = (at(i + ahead + 1), at(i - back));
            for c in 0..4 {
                sum[c] += add[c] - remove[c];
            }
        }
    })
}

fn color_matrix(image: &Image, matrix: &ColorMatrix) -> Image {
    let m = matrix.0;
    par_rows(image.width, image.height, |y, line| {
        for (x, out) in line.iter_mut().enumerate() {
            let [r, g, b, a] = unpremultiply(image.pixels[y * image.width + x]);
            *out = premultiply(std::array::from_fn(|row| {
                let k = &m[row * 5..row * 5 + 5];
                k[0] * r + k[1] * g + k[2] * b + k[3] * a + k[4]
            }));
        }
    })
}

fn composite(a: &Image, b: &Image, operator: &CompositeOperator) -> Image {
    par_rows(a.width, a.height, |y, line| {
        for (x, out) in line.iter_mut().enumerate() {
            let (i1, i2) = (a.pixels[y * a.width + x], b.pixels[y * a.width + x]);
            *out = match operator {
                CompositeOperator::Arithmetic(k) => {
                    let mut out: [f32; 4] = std::array::from_fn(|c| {
                        (k.k1 * i1[c] * i2[c] + k.k2 * i1[c] + k.k3 * i2[c] + k.k4).clamp(0.0, 1.0)
                    });
                    for c in 0..3 {
                        out[c] = out[c].min(out[3]);
                    }
                    out
                }
                CompositeOperator::In => i1.map(|c| c * i2[3]),
                CompositeOperator::Out => i1.map(|c| c * (1.0 - i2[3])),
                CompositeOperator::Atop => {
                    std::array::from_fn(|c| i1[c] * i2[3] + i2[c] * (1.0 - i1[3]))
                }
                CompositeOperator::Xor => {
                    std::array::from_fn(|c| i1[c] * (1.0 - i2[3]) + i2[c] * (1.0 - i1[3]))
                }
                _ => std::array::from_fn(|c| i1[c] + i2[c] * (1.0 - i1[3])),
            };
        }
    })
}

fn convolve(image: &Image, kernel: &ConvolutionKernel) -> Image {
    let (cols, rows) = (kernel.columns as isize, kernel.rows as isize);
    let (tx, ty) = (kernel.target_x as isize, kernel.target_y as isize);
    let divisor = if kernel.divisor == 0.0 {
        1.0
    } else {
        kernel.divisor
    };
    par_rows(image.width, image.height, |y, line| {
        let y = y as isize;
        for (x, out) in line.iter_mut().enumerate() {
            let x = x as isize;
            let mut sum = [0.0f32; 4];
            for j in 0..rows {
                for i in 0..cols {
                    let weight = kernel.values[((rows - 1 - j) * cols + (cols - 1 - i)) as usize];
                    let p = image.at(x - tx + i, y - ty + j, kernel.edge_mode);
                    let p = if kernel.preserve_alpha {
                        unpremultiply(p)
                    } else {
                        p
                    };
                    for c in 0..4 {
                        sum[c] += p[c] * weight;
                    }
                }
            }
            let own = image.at(x, y, EdgeMode::None);
            let value: [f32; 4] = std::array::from_fn(|c| sum[c] / divisor + kernel.bias);
            *out = if kernel.preserve_alpha {
                premultiply([value[0], value[1], value[2], own[3]])
            } else {
                let a = value[3].clamp(0.0, 1.0);
                [
                    value[0].clamp(0.0, a),
                    value[1].clamp(0.0, a),
                    value[2].clamp(0.0, a),
                    a,
                ]
            };
        }
    })
}

fn displace(image: &Image, map: &Image, scale: f32, x: ColorChannel, y: ColorChannel) -> Image {
    let pick = |p: [f32; 4], channel: ColorChannel| match channel {
        ColorChannel::Red => p[0],
        ColorChannel::Green => p[1],
        ColorChannel::Blue => p[2],
        ColorChannel::Alpha => p[3],
    };
    par_rows(image.width, image.height, |py, line| {
        for (px, out) in line.iter_mut().enumerate() {
            let m = unpremultiply(map.pixels[py * image.width + px]);
            let dx = scale * (pick(m, x) - 0.5);
            let dy = scale * (pick(m, y) - 0.5);
            *out = image.sample(px as f32 + dx, py as f32 + dy);
        }
    })
}

/// Whether a filter graph needs this evaluator rather than vello_cpu, which runs only single
/// blur, shadow, offset and flood primitives.
pub fn needs_cpu(filter: &Filter) -> bool {
    match filter.nodes() {
        [node] => !matches!(
            node.effect,
            FilterEffect::GaussianBlur(_)
                | FilterEffect::DropShadow(_)
                | FilterEffect::Offset(_)
                | FilterEffect::Flood(_)
        ),
        _ => true,
    }
}

fn specular(image: &Image, lighting: &SpecularLightingFilter, place: &Placement) -> Image {
    let alpha = |x: isize, y: isize| image.at(x, y, EdgeMode::Duplicate)[3];
    let surface = lighting.surface_scale;
    let [lr, lg, lb, _] = lighting.lighting_color.components;
    par_rows(image.width, image.height, |py, line| {
        let py = py as isize;
        for (px, out) in line.iter_mut().enumerate() {
            let px = px as isize;
            let a = |dx: isize, dy: isize| alpha(px + dx, py + dy);
            let nx = -surface
                * 0.25
                * ((a(1, -1) + 2.0 * a(1, 0) + a(1, 1)) - (a(-1, -1) + 2.0 * a(-1, 0) + a(-1, 1)));
            let ny = -surface
                * 0.25
                * ((a(-1, 1) + 2.0 * a(0, 1) + a(1, 1)) - (a(-1, -1) + 2.0 * a(0, -1) + a(1, -1)));
            let n_len = (nx * nx + ny * ny + 1.0).sqrt();
            let n = [nx / n_len, ny / n_len, 1.0 / n_len];
            let ux = (place.origin.0 + px as f32 - place.local.0) / place.scale;
            let uy = (place.origin.1 + py as f32 - place.local.1) / place.scale;
            let uz = surface * a(0, 0);
            let l = match &lighting.light_source {
                LightSource::Point(light) => [light.x - ux, light.y - uy, light.z - uz],
                LightSource::Spot(light) => [light.x - ux, light.y - uy, light.z - uz],
                LightSource::Distant(light) => {
                    let (az, el) = (light.azimuth.to_radians(), light.elevation.to_radians());
                    [az.cos() * el.cos(), az.sin() * el.cos(), el.sin()]
                }
            };
            let l_len = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt().max(1e-6);
            let h = [l[0] / l_len, l[1] / l_len, l[2] / l_len + 1.0];
            let h_len = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt().max(1e-6);
            let dot = ((n[0] * h[0] + n[1] * h[1] + n[2] * h[2]) / h_len).max(0.0);
            let k = lighting.specular_constant * dot.powf(lighting.specular_exponent);
            let (r, g, b) = ((lr * k).min(1.0), (lg * k).min(1.0), (lb * k).min(1.0));
            *out = [r, g, b, r.max(g).max(b)];
        }
    })
}

const BSIZE: usize = 0x100;
const BM: i64 = 0xff;
const PERLIN_N: f64 = 4096.0;
const RAND_M: i64 = 2147483647;

struct Lattice {
    selector: Vec<usize>,
    gradient: Vec<[[f64; 2]; BSIZE + BSIZE + 2]>,
}

fn random(seed: i64) -> i64 {
    let seed = 16807 * (seed % 127773) - 2836 * (seed / 127773);
    if seed <= 0 { seed + RAND_M } else { seed }
}

impl Lattice {
    fn new(seed: i64) -> Self {
        let mut seed = seed;
        if seed <= 0 {
            seed = -(seed % (RAND_M - 1)) + 1;
        }
        if seed > RAND_M - 1 {
            seed = RAND_M - 1;
        }
        let mut selector = vec![0usize; BSIZE + BSIZE + 2];
        let mut gradient = vec![[[0.0f64; 2]; BSIZE + BSIZE + 2]; 4];
        for channel in gradient.iter_mut() {
            for i in 0..BSIZE {
                selector[i] = i;
                for j in 0..2 {
                    seed = random(seed);
                    channel[i][j] =
                        ((seed % (BSIZE as i64 * 2)) - BSIZE as i64) as f64 / BSIZE as f64;
                }
                let s = (channel[i][0] * channel[i][0] + channel[i][1] * channel[i][1]).sqrt();
                if s > 0.0 {
                    channel[i][0] /= s;
                    channel[i][1] /= s;
                }
            }
        }
        for i in (1..BSIZE).rev() {
            seed = random(seed);
            let j = (seed % BSIZE as i64) as usize;
            selector.swap(i, j);
        }
        for i in 0..BSIZE + 2 {
            selector[BSIZE + i] = selector[i];
            for channel in gradient.iter_mut() {
                channel[BSIZE + i] = channel[i];
            }
        }
        Self { selector, gradient }
    }

    fn noise2(&self, channel: usize, x: f64, y: f64) -> f64 {
        let s_curve = |t: f64| t * t * (3.0 - 2.0 * t);
        let t = x + PERLIN_N;
        let bx0 = (t as i64) & BM;
        let bx1 = (bx0 + 1) & BM;
        let rx0 = t - (t as i64) as f64;
        let rx1 = rx0 - 1.0;
        let t = y + PERLIN_N;
        let by0 = (t as i64) & BM;
        let by1 = (by0 + 1) & BM;
        let ry0 = t - (t as i64) as f64;
        let ry1 = ry0 - 1.0;
        let i = self.selector[bx0 as usize];
        let j = self.selector[bx1 as usize];
        let b00 = self.selector[i + by0 as usize];
        let b10 = self.selector[j + by0 as usize];
        let b01 = self.selector[i + by1 as usize];
        let b11 = self.selector[j + by1 as usize];
        let (sx, sy) = (s_curve(rx0), s_curve(ry0));
        let g = &self.gradient[channel];
        let u = rx0 * g[b00][0] + ry0 * g[b00][1];
        let v = rx1 * g[b10][0] + ry0 * g[b10][1];
        let a = u + sx * (v - u);
        let u = rx0 * g[b01][0] + ry1 * g[b01][1];
        let v = rx1 * g[b11][0] + ry1 * g[b11][1];
        let b = u + sx * (v - u);
        a + sy * (b - a)
    }
}

type NoiseKey = (i64, u32, u32, u32, bool, usize, usize, i32, i32);

/// Turbulence depends only on its parameters and placement, so repaints reuse it.
fn noise(width: usize, height: usize, turbulence: &TurbulenceFilter, place: &Placement) -> Image {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<NoiseKey, Arc<Image>>>> = OnceLock::new();
    let fractal = turbulence.turbulence_type == TurbulenceType::FractalNoise;
    let key: NoiseKey = (
        turbulence.seed.round() as i64,
        turbulence.base_frequency_x.to_bits(),
        turbulence.base_frequency_y.to_bits(),
        turbulence.num_octaves,
        fractal,
        width,
        height,
        ((place.origin.0 - place.local.0) * 64.0) as i32,
        ((place.origin.1 - place.local.1) * 64.0) as i32,
    );
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return (**hit).clone();
    }
    let lattice = Lattice::new(turbulence.seed.round() as i64);
    let (fx, fy) = (
        turbulence.base_frequency_x as f64,
        turbulence.base_frequency_y as f64,
    );
    let octaves = turbulence.num_octaves.max(1);
    let out = par_rows(width, height, |py, line| {
        for (px, out) in line.iter_mut().enumerate() {
            let ux = ((place.origin.0 + px as f32 - place.local.0) / place.scale) as f64;
            let uy = ((place.origin.1 + py as f32 - place.local.1) / place.scale) as f64;
            let value: [f32; 4] = std::array::from_fn(|channel| {
                let (mut x, mut y, mut ratio, mut sum) = (ux * fx, uy * fy, 1.0, 0.0);
                for _ in 0..octaves {
                    let n = lattice.noise2(channel, x, y);
                    sum += if fractal { n } else { n.abs() } / ratio;
                    x *= 2.0;
                    y *= 2.0;
                    ratio *= 2.0;
                }
                (if fractal { (sum + 1.0) / 2.0 } else { sum }) as f32
            });
            *out = premultiply(value);
        }
    });
    let mut cache = cache.lock().unwrap();
    if cache.len() > 64 {
        cache.clear();
    }
    cache.insert(key, Arc::new(out.clone()));
    out
}
