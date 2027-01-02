"""Makes the trail's models: three weights of each from a full one.

Run with a Python that has bpy, numpy, scipy and pillow:
    python lighten.py <folder of downloads> <out folder> [name ...]

Each download is a Poly Haven asset as its 1k glTF with its alpha map beside
it. What comes out keeps its real size in metres, stands with its foot on the
origin (or lies along X), and shares one set of maps across its weights.
"""

import json
import os
import struct
import sys

import bpy
import numpy as np
from PIL import Image, ImageFilter
from scipy.sparse import coo_matrix
from scipy.sparse.csgraph import connected_components

# name: asset, its parts, map side, triangles near, far and farthest, options.
MODELS = {
    "boulder_tall": ("namaqualand_boulder_03", "", 1024, (9000, 2000, 300), {}),
    "boulder_wide": ("namaqualand_boulder_04", "", 1024, (9000, 2000, 300), {}),
    "rock_slab": ("namaqualand_boulder_02", "", 1024, (4000, 900, 160), {}),
    "rock_small": ("namaqualand_boulder_05", "", 512, (2500, 600, 120), {}),
    "pebble": ("namaqualand_rocks_01", "_a", 512, (900, 250, 60), {}),
    "tree_leaning": ("island_tree_01", "", 1024, (36000, 11000, 12), {"picture": True}),
    "tree_low": ("island_tree_02", "", 1024, (32000, 10000, 12), {"picture": True}),
    "bush_wide": ("searsia_burchellii", "medium", 1024, (12000, 3200, 12), {"picture": True}),
    "bush_round": ("searsia_lucida", "_d_", 1024, (9000, 2400, 12), {"picture": True}),
    "fern": ("fern_02", "_b", 512, (2384, 800, 160), {"cards": True}),
    "periwinkle": ("periwinkle_plant", "_02_", 512, (3600, 1000, 260), {}),
    "gazania": ("flower_gazania", "_h_", 512, (2600, 700, 120), {"cards": True}),
    "succulent": ("cheiridopsis_succulent", "_h_", 512, (4500, 1300, 500), {}),
    "iceplant": ("crystalline_iceplant", "_a_", 512, (2200, 600, 120), {"cards": True}),
    "tussock": ("grass_medium_02", "_e", 512, (1664, 500, 110), {"cards": True}),
    "log": ("dead_tree_trunk_02", "", 1024, (7000, 1500, 260), {"lay": True}),
    "log_thin": ("dead_tree_trunk", "", 1024, (4500, 1000, 180), {"lay": True}),
    "driftwood": ("dead_quiver_trunk", "", 512, (3500, 800, 160), {"lay": True}),
    "branch": ("dry_branches_medium_01", "_a", 512, (1800, 500, 90), {"lay": True}),
    "roots": ("root_cluster_02", "_f", 512, (2600, 700, 120), {"lay": True}),
    "shell": ("lambis_shell", "", 512, (1200, 300, 60), {}),
    "bark": ("bark_debris_01", "_d", 512, (900, 250, 50), {"lay": True}),
}


class Group:
    """Triangles of one material, corner by corner."""

    def __init__(self, pos, nor, uv):
        self.pos, self.nor, self.uv = pos, nor, uv

    def __len__(self):
        return len(self.pos)

    def take(self, which):
        return Group(self.pos[which], self.nor[which], self.uv[which])

    def islands(self):
        """Which connected piece each triangle is of."""
        flat = np.round(self.pos.reshape(-1, 3), 5)
        _, weld = np.unique(flat, axis=0, return_inverse=True)
        t = weld.reshape(-1, 3)
        n = t.max() + 1
        edges = (np.r_[t[:, 0], t[:, 1]], np.r_[t[:, 1], t[:, 2]])
        graph = coo_matrix((np.ones(2 * len(t)), edges), shape=(n, n))
        _, label = connected_components(graph, directed=False)
        _, out = np.unique(label[t[:, 0]], return_inverse=True)
        return out.ravel()


def read(path, want):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=path)
    groups = {}
    for o in bpy.context.scene.objects:
        if o.type != "MESH" or (want and want not in o.name.replace(".", "_") + "_"):
            continue
        me = o.data
        me.calc_loop_triangles()
        n = len(me.loop_triangles)
        loops, mat = np.empty(n * 3, "i4"), np.empty(n, "i4")
        me.loop_triangles.foreach_get("loops", loops)
        me.loop_triangles.foreach_get("material_index", mat)
        at = np.empty(len(me.loops), "i4")
        me.loops.foreach_get("vertex_index", at)
        co = np.empty(len(me.vertices) * 3, "f4")
        me.vertices.foreach_get("co", co)
        world = np.array(o.matrix_world)
        co = co.reshape(-1, 3) @ world[:3, :3].T + world[:3, 3]
        nor = np.empty(len(me.loops) * 3, "f4")
        me.corner_normals.foreach_get("vector", nor)
        nor = nor.reshape(-1, 3) @ world[:3, :3].T
        nor /= np.maximum(np.linalg.norm(nor, axis=1, keepdims=True), 1e-9)
        uv = np.empty(len(me.loops) * 2, "f4")
        me.uv_layers[0].data.foreach_get("uv", uv)
        uv = uv.reshape(-1, 2)
        for k, m in enumerate(me.materials):
            l = loops.reshape(-1, 3)[mat == k]
            if len(l):
                g = Group(co[at[l]], nor[l], uv[l])
                old = groups.get(m.name)
                if old:
                    g = Group(*(np.concatenate(p) for p in zip(
                        (old.pos, old.nor, old.uv), (g.pos, g.nor, g.uv))))
                groups[m.name] = g
        break
    return groups


def collapse(g, target):
    """Blender's edge collapse, which keeps map seams where they were."""
    if len(g) <= target:
        return g
    flat = g.pos.reshape(-1, 3)
    _, first, weld = np.unique(np.round(flat, 5), axis=0, return_index=True, return_inverse=True)
    faces = weld.reshape(-1, 3)
    good = (faces[:, 0] != faces[:, 1]) & (faces[:, 1] != faces[:, 2]) & (faces[:, 0] != faces[:, 2])
    faces, uv = faces[good], g.uv[good]
    me = bpy.data.meshes.new("m")
    me.from_pydata(flat[first], [], faces.tolist())
    me.uv_layers.new(name="uv").data.foreach_set("uv", uv.reshape(-1).astype("f4"))
    me.polygons.foreach_set("use_smooth", np.ones(len(faces), bool))
    o = bpy.data.objects.new("m", me)
    bpy.context.scene.collection.objects.link(o)
    mod = o.modifiers.new("d", "DECIMATE")
    mod.ratio = target / len(faces)
    made = o.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh()
    made.calc_loop_triangles()
    n = len(made.loop_triangles)
    loops = np.empty(n * 3, "i4")
    made.loop_triangles.foreach_get("loops", loops)
    at = np.empty(len(made.loops), "i4")
    made.loops.foreach_get("vertex_index", at)
    co = np.empty(len(made.vertices) * 3, "f4")
    made.vertices.foreach_get("co", co)
    nor = np.empty(len(made.loops) * 3, "f4")
    made.corner_normals.foreach_get("vector", nor)
    uv = np.empty(len(made.loops) * 2, "f4")
    made.uv_layers[0].data.foreach_get("uv", uv)
    l = loops.reshape(-1, 3)
    out = Group(co.reshape(-1, 3)[at[l]], nor.reshape(-1, 3)[l], uv.reshape(-1, 2)[l])
    bpy.data.objects.remove(o)
    bpy.data.meshes.remove(me)
    return out


def flatten(g):
    """Each piece as one quad wearing the same patch of its map."""
    label = g.islands()
    order = np.argsort(label, kind="stable")
    cuts = np.r_[0, np.flatnonzero(np.diff(label[order])) + 1, len(order)]
    pos, uv = [], []
    for a, b in zip(cuts[:-1], cuts[1:]):
        t = order[a:b]
        p, q = g.pos[t].reshape(-1, 3), g.uv[t].reshape(-1, 2)
        # The quad lies along the piece's own run across its map.
        mid = q.mean(0)
        _, _, axes = np.linalg.svd(q - mid, full_matrices=False)
        s = (q - mid) @ axes.T
        fit, *_ = np.linalg.lstsq(np.c_[s, np.ones(len(s))], p, rcond=None)
        lo, hi = s.min(0), s.max(0)
        c = np.array([[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]])
        pos.append(np.c_[c, np.ones(4)] @ fit)
        uv.append(c @ axes + mid)
    pos, uv = np.array(pos), np.array(uv)
    tri = np.array([[0, 1, 2], [0, 2, 3]])
    pos, uv = pos[:, tri].reshape(-1, 3, 3), uv[:, tri].reshape(-1, 3, 2)
    return Group(pos, np.zeros_like(pos), uv)


def prune(g, keep, swell=0.42):
    """Fewer pieces, each larger by about what went, so the crown stays full."""
    label = g.islands()
    count = label.max() + 1
    if count <= keep:
        return g
    size = np.zeros(count)
    area = np.linalg.norm(np.cross(g.pos[:, 1] - g.pos[:, 0], g.pos[:, 2] - g.pos[:, 0]), axis=1)
    np.add.at(size, label, area)
    # The largest count for more in the draw, and the draw is always the same.
    draw = np.random.default_rng(7).random(count) ** (1.0 / np.maximum(size / size.mean(), 1e-3))
    chosen = np.zeros(count, bool)
    chosen[np.argsort(-draw)[:keep]] = True
    out = g.take(chosen[label])
    label = label[chosen[label]]
    grown = (size.sum() / size[chosen].sum()) ** swell
    middle = np.zeros((count, 3))
    hits = np.bincount(label, minlength=count)[:, None]
    np.add.at(middle, label, out.pos.mean(1))
    middle = (middle / np.maximum(hits, 1))[label][:, None]
    return Group(middle + (out.pos - middle) * grown, out.nor, out.uv)


def leafy(g, crown, share=0.55):
    """Light a crown as one soft mass, its leaves facing out of it."""
    out = g.pos - crown
    out /= np.maximum(np.linalg.norm(out, axis=2, keepdims=True), 1e-6)
    face = np.cross(g.pos[:, 1] - g.pos[:, 0], g.pos[:, 2] - g.pos[:, 0])
    face /= np.maximum(np.linalg.norm(face, axis=1, keepdims=True), 1e-12)
    back = (face * out.mean(1)).sum(1) < 0
    pos, uv = g.pos.copy(), g.uv.copy()
    pos[back], uv[back] = pos[back][:, ::-1], uv[back][:, ::-1]
    out[back] = out[back][:, ::-1]
    face[back] *= -1
    nor = out * share + face[:, None] * (1 - share)
    nor /= np.maximum(np.linalg.norm(nor, axis=2, keepdims=True), 1e-6)
    return Group(pos, nor, uv)


def picture(source, groups, out, name, side=512):
    """Crossed cards wearing renders of the plant from two sides. Only its
    own color is baked, so the game still lights it."""
    scene = bpy.context.scene
    for o in list(scene.objects):
        bpy.data.objects.remove(o)
    spec = {m["name"]: m for m in source.values()}
    for n, g in groups.items():
        me = bpy.data.meshes.new(n)
        flat = g.pos.reshape(-1, 3)
        me.from_pydata(flat.tolist(), [], np.arange(len(flat)).reshape(-1, 3).tolist())
        me.uv_layers.new(name="uv").data.foreach_set("uv", g.uv.reshape(-1).astype("f4"))
        mat = bpy.data.materials.new(n)
        mat.use_nodes = True
        nodes, links = mat.node_tree.nodes, mat.node_tree.links
        nodes.clear()
        image = nodes.new("ShaderNodeTexImage")
        image.image = bpy.data.images.load(os.path.abspath(f"{out}/{spec[n]['color']}"))
        glow, clear = nodes.new("ShaderNodeEmission"), nodes.new("ShaderNodeBsdfTransparent")
        mix, end = nodes.new("ShaderNodeMixShader"), nodes.new("ShaderNodeOutputMaterial")
        # Its own shade goes into the color, as cards can't shade each other.
        shade, dim = nodes.new("ShaderNodeAmbientOcclusion"), nodes.new("ShaderNodeMixRGB")
        shade.inputs["Distance"].default_value = 0.6
        dim.blend_type = "MULTIPLY"
        dim.inputs[0].default_value = 0.6
        links.new(image.outputs["Color"], dim.inputs[1])
        links.new(shade.outputs["Color"], dim.inputs[2])
        links.new(dim.outputs[0], glow.inputs["Color"])
        if spec[n].get("alphaMode"):
            links.new(image.outputs["Alpha"], mix.inputs[0])
        else:
            mix.inputs[0].default_value = 1.0
        links.new(clear.outputs[0], mix.inputs[1])
        links.new(glow.outputs[0], mix.inputs[2])
        links.new(mix.outputs[0], end.inputs["Surface"])
        me.materials.append(mat)
        scene.collection.objects.link(bpy.data.objects.new(n, me))
    every = np.concatenate([g.pos.reshape(-1, 3) for g in groups.values()])
    lo, hi = every.min(0), every.max(0)
    lo[2] = max(lo[2], -0.05)
    wide = float(max(np.abs(every[:, :2]).max() * 2, hi[2] - lo[2]))
    camera = bpy.data.objects.new("eye", bpy.data.cameras.new("eye"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    camera.data.type = "ORTHO"
    camera.data.ortho_scale = wide
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 24
    scene.cycles.use_denoising = False
    scene.cycles.transparent_max_bounces = 64
    scene.render.film_transparent = True
    scene.view_settings.view_transform = "Standard"
    scene.render.resolution_x = scene.render.resolution_y = side
    sheet = Image.new("RGBA", (side * 2, side))
    pos, nor, uv = [], [], []
    for k, turn in enumerate((0.0, np.pi / 2)):
        right = np.array([np.cos(turn), np.sin(turn), 0.0])
        back = np.array([np.sin(turn), -np.cos(turn), 0.0])
        camera.location = back * 50 + [0, 0, lo[2] + wide / 2]
        camera.rotation_euler = (np.pi / 2, 0, turn)
        scene.render.filepath = os.path.abspath(f"{out}/_{k}.png")
        bpy.ops.render.render(write_still=True)
        sheet.paste(Image.open(scene.render.filepath), (side * k, 0))
        os.remove(scene.render.filepath)
        # Bowed a little, so no side of it is ever a line.
        for a, b in ((0.0, 0.5), (0.5, 1.0)):
            c = [(a, 0), (b, 0), (b, 1), (a, 1)]
            bow = lambda u: back * (0.5 - abs(u - 0.5)) * wide * 0.12
            p = [right * (u - 0.5) * wide + bow(u) + [0, 0, lo[2] + v * wide] for u, v in c]
            n = [right * (u - 0.5) * 1.6 + back * 0.5 + [0, 0, 0.25 + 0.5 * v] for u, v in c]
            q = [((k + u) / 2, v) for u, v in c]
            for t in ((0, 1, 2), (0, 2, 3)):
                pos.append([p[i] for i in t])
                nor.append([n[i] / np.linalg.norm(n[i]) for i in t])
                uv.append([q[i] for i in t])
    color = np.array(sheet).astype(float)
    solid = color[..., 3] > 128
    color[~solid, :3] = color[solid, :3].mean(0)
    sheet = Image.fromarray(color.astype("u1"), "RGBA")
    sheet.save(f"{out}/{name}_picture.png", optimize=True)
    source["picture"] = {
        "name": "picture",
        "doubleSided": True,
        "alphaMode": "MASK",
        "alphaCutoff": 0.35,
        "color": f"{name}_picture.png",
        "repeat": None,
    }
    return {"picture": Group(np.array(pos), np.array(nor), np.array(uv))}


def lighter(groups, target, options, level):
    names = list(groups)
    leaves = [n for n in names if "leaves" in n]
    total = sum(len(g) for g in groups.values())
    out = {}
    for name, g in groups.items():
        if name in leaves:
            budget = int(target * 0.68)
            # A leaf of two triangles already is a quad.
            quads = flatten(g) if len(g) > 2 * (g.islands().max() + 1) else g
            made = prune(quads, budget // 2, 0.5 if level == 0 else 0.44)
            crown = g.pos.reshape(-1, 3).mean(0) - [0, 0, 0.25 * np.ptp(g.pos[..., 2])]
            out[name] = leafy(made, crown)
            continue
        others = sum(len(groups[n]) for n in names if n not in leaves)
        budget = max(int(target * (0.32 if leaves else 1.0) * max(len(g) / others, 0.12)), 24)
        if options.get("cards") and level == 2:
            out[name] = leafy(prune(flatten(g), budget // 2, 0.3), g.pos.reshape(-1, 3).mean(0) * [1, 1, 0], 0.5)
            continue
        if len(g) <= budget:
            out[name] = g
            continue
        pieces = g.islands().max() + 1
        if pieces * 8 > budget:
            g = prune(g, max(budget // 9, 1), 0.15)
        out[name] = collapse(g, budget)
    return out


def settle(groups, lay):
    """Foot on the origin, or lying along X."""
    every = np.concatenate([g.pos.reshape(-1, 3) for g in groups.values()])
    turn = np.eye(3)
    if lay:
        size = np.ptp(every, axis=0)
        if size[2] == size.max():
            turn = np.array([[0, 0, 1], [0, 1, 0], [-1, 0, 0]], float)
        elif size[1] > size[0]:
            turn = np.array([[0, 1, 0], [-1, 0, 0], [0, 0, 1]], float)
        stood = size[2] == size.max()
        every = every @ turn.T
        foot = (every.min(0) + every.max(0)) / 2
        foot[2] = np.quantile(every[:, 2], 0.06) if stood else 0.0
    else:
        low = every[every[:, 2] < every[:, 2].min() + 0.15 * np.ptp(every[:, 2])]
        foot = np.r_[(low[:, :2].min(0) + low[:, :2].max(0)) / 2, 0.0]
    return {
        n: Group(g.pos @ turn.T - foot, g.nor @ turn.T, g.uv) for n, g in groups.items()
    }


def both_faces(g):
    """A face for each side, lit from its own. Seen from behind, a leaf that
    only says it has two sides is lit as if from under the ground."""
    a, b, c = (g.pos[:, k] for k in range(3))
    flat = np.cross(b - a, c - a)
    flat /= np.maximum(np.linalg.norm(flat, axis=1, keepdims=True), 1e-12)
    nor = g.nor - 2 * (g.nor * flat[:, None]).sum(2, keepdims=True) * flat[:, None]
    front = g.nor.copy()
    for n in (front, nor):
        n[..., 2] = np.abs(n[..., 2])
    return Group(
        np.r_[g.pos, g.pos[:, ::-1]], np.r_[front, nor[:, ::-1]], np.r_[g.uv, g.uv[:, ::-1]]
    )


def maps(asset, source, out, side):
    """Shrinks the maps, folding an alpha map into its color map."""
    made = {}
    folder = os.path.dirname(source)
    spec = json.load(open(source))
    masks = [f for f in os.listdir(folder + "/textures") if "alpha" in f or "opacity" in f]

    def image(index):
        return spec["images"][spec["textures"][index]["source"]]["uri"]

    def save(uri, alpha=None):
        stem = os.path.basename(uri).rsplit("_1k", 1)[0]
        name = f"{stem}.{'png' if alpha else 'jpg'}"
        if name not in made.values():
            img = Image.open(f"{folder}/{uri}").convert("RGB")
            if side < img.width:
                img = img.resize((side, side), Image.LANCZOS)
            if alpha:
                mask = Image.open(f"{folder}/textures/{alpha}").convert("L")
                mask = mask.resize((side, side), Image.LANCZOS)
                # Color runs on a little past the edge, then goes flat.
                keep = mask.point(lambda v: 255 if v > 90 else 0)
                flat = Image.new("RGB", img.size, tuple(np.array(img)[np.array(keep) > 0].mean(0).astype(int)))
                spread = img
                solid = Image.composite(img, flat, keep)
                for _ in range(5):
                    spread = Image.composite(img, solid.filter(ImageFilter.BoxBlur(2)), keep)
                    solid = spread
                near = keep.filter(ImageFilter.MaxFilter(9))
                img = Image.composite(solid, flat, near)
                img.putalpha(mask)
                img.save(f"{out}/{name}", optimize=True)
            else:
                img.save(f"{out}/{name}", quality=84, optimize=True)
        return name

    for m in spec["materials"]:
        pbr = m["pbrMetallicRoughness"]
        color = image(pbr["baseColorTexture"]["index"])
        # A tree's alpha map is of its leaves alone.
        mask = next((a for a in masks if "leaves" not in a or "leaves" in m["name"]), None)
        cut = mask if mask and "diff" in color else None
        if cut and "leaves" in cut and "leaves" not in color:
            cut = None
        made[m["name"]] = {
            "name": m["name"],
            "doubleSided": bool(cut) or "leaves" in m["name"],
            **({"alphaMode": "MASK", "alphaCutoff": 0.4} if cut else {}),
            "color": save(color, cut),
            "normal": save(image(m["normalTexture"]["index"])),
            "rough": save(image(pbr["metallicRoughnessTexture"]["index"])),
            "repeat": pbr["baseColorTexture"].get("extensions", {}).get("KHR_texture_transform"),
        }
    return made


def write(path, groups, materials):
    buffers, views, accessors, primitives, used = b"", [], [], [], []

    def add(array, kind, target, bounds=False):
        nonlocal buffers
        buffers += b"\0" * (-len(buffers) % 4)
        views.append({"buffer": 0, "byteOffset": len(buffers), "byteLength": array.nbytes, "target": target})
        entry = {
            "bufferView": len(views) - 1,
            "componentType": {"f4": 5126, "u2": 5123, "u4": 5125}[array.dtype.str[1:]],
            "count": len(array) if kind != "SCALAR" else array.size,
            "type": kind,
        }
        if bounds:
            entry |= {"min": array.min(0).tolist(), "max": array.max(0).tolist()}
        accessors.append(entry)
        buffers += array.tobytes()
        return len(accessors) - 1

    for name, g in groups.items():
        if not len(g):
            continue
        # From afar there is nothing but the light to tell a plant by.
        two = path.endswith("_speck") and materials[name].get("doubleSided")
        if two:
            g = both_faces(g)
        uv = g.uv.reshape(-1, 2).copy()
        repeat = materials[name]["repeat"]
        uv[:, 1] = 1 - uv[:, 1]
        if repeat:
            uv = uv * repeat.get("scale", [1, 1]) + repeat.get("offset", [0, 0])
        pos = g.pos.reshape(-1, 3)[:, [0, 2, 1]] * [1, 1, -1]
        nor = g.nor.reshape(-1, 3)[:, [0, 2, 1]] * [1, 1, -1]
        corner = np.c_[np.round(pos, 5), np.round(nor, 2), np.round(uv, 5)].astype("f4")
        unique, index = np.unique(corner, axis=0, return_inverse=True)
        normal = unique[:, 3:6] / np.maximum(np.linalg.norm(unique[:, 3:6], axis=1, keepdims=True), 1e-6)
        small = "u2" if len(unique) < 65535 else "u4"
        primitives.append({
            "attributes": {
                "POSITION": add(unique[:, :3].astype("f4"), "VEC3", 34962, True),
                "NORMAL": add(normal.astype("f4"), "VEC3", 34962),
                "TEXCOORD_0": add(unique[:, 6:].astype("f4"), "VEC2", 34962),
            },
            "indices": add(index.ravel().astype(small), "SCALAR", 34963),
            "material": len(used),
        })
        used.append(name)
    images, textures, out = [], [], []

    def texture(file):
        if file not in images:
            images.append(file)
            textures.append({"source": len(textures), "sampler": 0})
        return {"index": images.index(file)}

    for name in used:
        m = materials[name]
        out.append({
            "name": name,
            **{k: m[k] for k in ("doubleSided", "alphaMode", "alphaCutoff") if m.get(k)},
            **({"doubleSided": False} if path.endswith("_speck") else {}),
            "pbrMetallicRoughness": {
                "baseColorTexture": texture(m["color"]),
                **({"metallicRoughnessTexture": texture(m["rough"])} if "rough" in m else {"roughnessFactor": 0.9}),
                "metallicFactor": 0.0,
            },
            **({"normalTexture": texture(m["normal"])} if "normal" in m else {}),
        })
    stem = os.path.basename(path)
    open(path + ".bin", "wb").write(buffers)
    gltf = {
        "asset": {"version": "2.0", "generator": "coastal-trail lighten.py"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": stem}],
        "meshes": [{"name": stem, "primitives": primitives}],
        "materials": out,
        "textures": textures,
        "images": [{"uri": f} for f in images],
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"uri": stem + ".bin", "byteLength": len(buffers)}],
    }
    json.dump(gltf, open(path + ".gltf", "w"), separators=(",", ":"))


def main():
    downloads, out = sys.argv[1:3]
    for name in sys.argv[3:] or MODELS:
        asset, part, side, targets, options = MODELS[name]
        source = f"{downloads}/{asset}/{asset}_1k.gltf"
        folder = f"{out}/{asset}"
        os.makedirs(folder, exist_ok=True)
        groups = settle(read(source, part), options.get("lay"))
        materials = maps(asset, source, folder, side)
        full = sum(len(g) for g in groups.values())
        every = np.concatenate([g.pos.reshape(-1, 3) for g in groups.values()])
        said = []
        for level, (suffix, target) in enumerate(zip(("", "_far", "_speck"), targets)):
            if options.get("picture") and level == 2:
                made = picture(materials, nearest, folder, name)
            else:
                made = lighter(groups, target, options, level)
            nearest = nearest if level else made
            write(f"{folder}/{name}{suffix}", made, materials)
            said.append(sum(len(g) for g in made.values()))
        size = [round(float(v), 2) for v in np.ptp(every, axis=0)]
        print(f"{name}: {size} m, {full} -> {said}", flush=True)


main()
