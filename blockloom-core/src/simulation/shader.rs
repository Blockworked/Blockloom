use super::*;
use blockloom_plugin_api::compute::{BindingKind, KernelBinding, KernelSchema};
use std::fmt::Write;

// Each stage has one source node. Its whole generated file is the diagnostic span.
pub(super) fn kernel(node: &Node, shape: Shape) -> Result<LoadoutKernel, String> {
    let name = format!("simulation_{}", node.id);
    let mut bindings = Vec::new();
    let mut source = String::new();
    let words = shape.words();
    for port in 0..=node.inputs.len() {
        let (label, kind, mode) = if port == node.inputs.len() {
            ("dst".into(), BindingKind::ReadWrite, "read_write")
        } else {
            (format!("src{port}"), BindingKind::Read, "read")
        };
        writeln!(
            source,
            "@group(0) @binding({port}) var<storage, {mode}> {label}: array<u32, {words}>;"
        )
        .unwrap();
        bindings.push(KernelBinding {
            name: label,
            binding: port as u32,
            kind,
        });
    }
    if matches!(node.op, Op::Drift { .. } | Op::Terrain { .. }) {
        source.push_str(HASH);
    }
    if matches!(node.op, Op::Terrain { .. }) {
        source.push_str(TERRAIN);
    }
    if matches!(node.op, Op::Drift { .. }) {
        source.push_str(DRIFT);
    }
    writeln!(
        source,
        "@compute @workgroup_size({GROUP})
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    let i = id.x;
    if (i >= {words}u) {{ return; }}"
    )
    .unwrap();
    emit(&mut source, node.op, shape);
    source.push_str("}\n");
    let schema = KernelSchema {
        file: format!("simulation/{name}.wgsl"),
        name,
        entry: "main".into(),
        workgroup_size: [GROUP, 1, 1],
        bindings,
        description: node.op.label().into(),
    };
    schema.check_definition()?;
    let info = blockloom_plugin_gpu::check_kernel(&schema, &source)?;
    let bytes = u64::from(words) * 4;
    if info.min_sizes.values().any(|&size| size != bytes) {
        return Err("Unexpected buffer stride: rebuild the editor and player together".into());
    }
    Ok(LoadoutKernel {
        plugin: "simulation".into(),
        schema,
        source,
    })
}

fn emit(source: &mut String, op: Op, shape: Shape) {
    match op {
        Op::Terrain {
            width,
            height,
            seed,
        } => writeln!(
            source,
            "    let x = (2u * (i % {width}u) + 1u) * 128u / {width}u;
    let y = (2u * (i / {width}u) + 1u) * 128u / {height}u;
    dst[i] = island(x, y, {seed}u);"
        ),
        Op::Diffuse { divisor } => {
            let Shape::Grid { width, .. } = shape else {
                unreachable!()
            };
            let words = shape.words();
            writeln!(
                source,
                "    let old = i32(src0[i]);
    var value = old;
    if (i % {width}u > 0u) {{ value += (i32(src0[i - 1u]) - old) / {divisor}i; }}
    if (i % {width}u + 1u < {width}u) {{ value += (i32(src0[i + 1u]) - old) / {divisor}i; }}
    if (i >= {width}u) {{ value += (i32(src0[i - {width}u]) - old) / {divisor}i; }}
    if (i + {width}u < {words}u) {{ value += (i32(src0[i + {width}u]) - old) / {divisor}i; }}
    dst[i] = u32(value);"
            )
        }
        Op::Flow { dx, dy } => {
            let Shape::Grid { width, height } = shape else {
                unreachable!()
            };
            let u = (-dx).rem_euclid(width as i32);
            let v = (-dy).rem_euclid(height as i32);
            writeln!(
                source,
                "    let x = (i % {width}u + {u}u) % {width}u;
    let y = (i / {width}u + {v}u) % {height}u;
    dst[i] = src0[x + y * {width}u];"
            )
        }
        Op::Drift { dx, dy } => writeln!(
            source,
            "    let x = src0[i] & 65535u;
    let y = src0[i] >> 16u;
    let phase = mix_bits(i);
    let nx = drift(x, y + (phase & 65535u), {dx}i);
    let ny = drift(y, x + (phase >> 16u), {dy}i);
    dst[i] = nx | (ny << 16u);"
        ),
        Op::Blend { weight } => writeln!(
            source,
            "    dst[i] = (src0[i] * {}u + src1[i] * {weight}u) / 100u;",
            100 - weight
        ),
        Op::Terrace { levels } => writeln!(
            source,
            "    let band = (src0[i] * {top}u + 32767u) / 65535u;
    dst[i] = band * 65535u / {top}u;",
            top = levels - 1
        ),
        Op::Delay { .. } | Op::Seed { .. } => unreachable!(),
    }
    .unwrap();
}

// Only the hash deliberately multiplies modulo 2^32.
const HASH: &str = "
fn mix_bits(n: u32) -> u32 {
    let a = (n ^ (n >> 16u)) * 0x7feb352du;
    let b = (a ^ (a >> 15u)) * 0x846ca68bu;
    return b ^ (b >> 16u);
}
";

const DRIFT: &str = "
fn drift(coord: u32, phase: u32, speed: i32) -> u32 {
    let wave = abs(i32((phase >> 7u) & 511u) - 256) - 32;
    return u32(i32(coord) + 65536 + wave * speed / 128) & 65535u;
}
";

const TERRAIN: &str = "
fn corner(x: u32, y: u32, seed: u32) -> u32 {
    return mix_bits(seed ^ (x + 1024u * y)) & 65535u;
}

fn layer(x: u32, y: u32, seed: u32, span: u32) -> u32 {
    let a = x / span;
    let b = y / span;
    let u = x % span;
    let v = y % span;
    let lo = corner(a, b, seed) * (span - u) + corner(a + 1u, b, seed) * u;
    let hi = corner(a, b + 1u, seed) * (span - u) + corner(a + 1u, b + 1u, seed) * u;
    return (lo * (span - v) + hi * v) / (span * span);
}

fn island(x: u32, y: u32, seed: u32) -> u32 {
    let h = (4u * layer(x, y, seed, 64u)
        + 2u * layer(x, y, seed ^ 457u, 32u)
        + layer(x, y, seed ^ 991u, 16u)) / 7u;
    let dx = i32(x) - 128;
    let dy = i32(y) - 128;
    let elevation = i32(h * 5u / 4u) - (dx * dx + dy * dy) * 2;
    return u32(clamp(elevation, 0, 65535));
}
";
