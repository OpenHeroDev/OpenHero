#!/usr/bin/env python3
"""Turn a 3D-print lightsaber part (STL) into a light, textured game model.

Print models have hundreds of thousands of triangles, no colours and no
texture coordinates. This measures the part's outline at each height, builds
a clean round shape from it, and bakes the fine detail into textures. See
issue #174.

It writes two files per part:

  NAME.glb       the model, with neutral bare-metal textures and a normal map
  NAME_mask.png  which area each spot belongs to, so players can pick colours:
                 red = main body, green = recessed accents, blue = shading.
                 This is the layout `UberHueable` reads (`paletteMaskMap`).
                 Worn edges are in neither area, so bare metal shows there.

The bottom of each part sits at the origin and the part points up (+Y), in
metres. `saber_length` in the glTF node's extras is the height at which the
next part goes: pommel, shroud, core, then emitter.

Needs Blender's Python module, whose version must match the Python version:

  pip install bpy
  python3 scripts/convert-saber-part.py emitter Emitter.STL --out converted

Only convert models whose licence allows changing and sharing them, and record
the author and licence. Check every result by eye. The method assumes a mostly
round part, and warns when pieces such as fins stick out from the body.
"""

from __future__ import annotations

import argparse
import math
import sys
from pathlib import Path

# S.A.B.E.R. parts lock together with a tab this long (mm), hidden once built.
LOCKING_TAB = 12.7
# How deep an emitter's bore is modelled (mm). The blade hides the rest.
BORE_DEPTH = 30.0
# Baking looks for the original surface from this far outside to this far
# inside the simplified one (mm).
BAKE_OUTSIDE = 0.9
BAKE_REACH = 5.0
# How much shape to keep. Ring grooves narrower than `groove` (mm) are left to
# the textures, and the outline may stray by `tolerance` (mm).
DETAIL = {
    "high": {"segments": 32, "texture_size": 1024, "groove": 0.0, "tolerance": 0.12},
    # Closer to SWTOR's own hilts: about 1,200 triangles for a whole hilt.
    "low": {"segments": 32, "texture_size": 512, "groove": 5.0, "tolerance": 0.12},
}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("kind", choices=("emitter", "shroud", "core", "pommel"))
    parser.add_argument("stl", type=Path, help="the part, in millimetres")
    parser.add_argument("--out", type=Path, default=Path("."), help="output folder")
    parser.add_argument("--name", help="output name (default: the kind)")
    parser.add_argument("--axis", choices="xyz", default="y", help="the hilt's long axis")
    parser.add_argument("--flip", action="store_true", help="the blade end points down")
    parser.add_argument("--trim-top", type=float, help="hidden length to drop at the blade end (mm)")
    parser.add_argument("--trim-bottom", type=float, default=0.0, help="the same at the other end")
    parser.add_argument("--accent-depth", type=float, default=0.5,
                        help="how far below the outer surface an accent starts (mm)")
    parser.add_argument("--detail", choices=DETAIL, default="high",
                        help="low draws narrow grooves in the textures instead of the shape, "
                             "closer to SWTOR's own hilts (default: high)")
    parser.add_argument("--segments", type=int, help="sides around the hilt (default: from --detail)")
    parser.add_argument("--texture-size", type=int, help="pixels (default: from --detail)")
    args = parser.parse_args()
    detail = DETAIL[args.detail]
    args.groove, args.tolerance = detail["groove"], detail["tolerance"]
    args.segments = detail["segments"] if args.segments is None else args.segments
    args.texture_size = detail["texture_size"] if args.texture_size is None else args.texture_size
    if args.trim_top is None:
        args.trim_top = LOCKING_TAB if args.kind == "pommel" else 0.0
    if args.segments < 3:
        parser.error("--segments must be at least 3")
    if not args.stl.is_file():
        parser.error(f"no such file: {args.stl}")
    args.name = args.name or args.kind
    return args


# Read the arguments before the slow import, so --help works without Blender.
ARGS = parse_args() if __name__ == "__main__" else None

try:
    import bpy
    from mathutils import Matrix, Vector
    from mathutils.bvhtree import BVHTree
except ImportError:
    sys.exit("Blender's Python module is missing. Install it with: pip install bpy")


def load_part(args: argparse.Namespace):
    """Loads the STL standing on Z, centred, with its visible bottom at 0."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    # Blender's own axes, so the file's coordinates arrive unchanged.
    bpy.ops.wm.stl_import(filepath=str(args.stl.resolve()), forward_axis="Y", up_axis="Z")
    part = bpy.context.object
    turn = {
        "x": Matrix.Rotation(-math.pi / 2, 4, "Y"),
        "y": Matrix.Rotation(math.pi / 2, 4, "X"),
        "z": Matrix.Identity(4),
    }[args.axis]
    if args.flip:
        turn = Matrix.Rotation(math.pi, 4, "X") @ turn
    part.data.transform(turn)
    points = [v.co for v in part.data.vertices]
    low = [min(p[i] for p in points) for i in range(3)]
    high = [max(p[i] for p in points) for i in range(3)]
    part.data.transform(Matrix.Translation(
        (-(low[0] + high[0]) / 2, -(low[1] + high[1]) / 2, -(low[2] + args.trim_bottom))
    ))
    length = high[2] - low[2] - args.trim_top - args.trim_bottom
    if length <= 0:
        sys.exit("The trims are longer than the part.")
    return part, length


def simplify(points, tolerance):
    """Drops outline points closer than `tolerance` to a straight line."""
    if len(points) < 3:
        return points
    (r0, z0), (r1, z1) = points[0], points[-1]
    span = math.hypot(r1 - r0, z1 - z0) or 1.0
    away = [abs((r1 - r0) * (z0 - z) - (r0 - r) * (z1 - z0)) / span for r, z in points[1:-1]]
    worst = max(range(len(away)), key=away.__getitem__)
    if away[worst] <= tolerance:
        return [points[0], points[-1]]
    split = worst + 1
    return simplify(points[: split + 1], tolerance)[:-1] + simplify(points[split:], tolerance)


def fill_grooves(outline, width):
    """Raises dips narrower than `width` to the level of their edges."""
    if width <= 0:
        return outline
    step = (outline[-1][1] - outline[0][1]) / (len(outline) - 1)
    reach = max(round(width / step / 2), 1)

    def spread(values, pick):
        return [pick(values[max(i - reach, 0): i + reach + 1]) for i in range(len(values))]

    # Widening every ridge and then narrowing it again closes the gaps between.
    # The empty space past each end keeps bevelled ends as they are.
    beyond = [0.0] * reach
    # A groove deeper than baking can reach has to stay in the shape.
    filled = spread(spread(beyond + [r for r, _ in outline] + beyond, max), min)[reach:-reach]
    return [(f if f - r < BAKE_REACH - 0.5 else r, z) for f, (r, z) in zip(filled, outline)]


def measure_outline(part, length, groove, tolerance, step=0.2, rays=72):
    """The part's usual radius at each height, and how much sticks out past it."""
    tree = BVHTree.FromObject(part, bpy.context.evaluated_depsgraph_get())
    start = max(part.dimensions) * 2
    steps = max(int(length / step), 1)
    outline, sticking_out, total = [], 0, 0
    for i in range(steps + 1):
        height = length * i / steps
        # Just inside the ends, where a ray would otherwise graze a flat face.
        level = min(max(height, 0.03), length - 0.03)
        radii = []
        for k in range(rays):
            angle = 2 * math.pi * (k + 0.37) / rays
            out = Vector((math.cos(angle), math.sin(angle), 0))
            hit = tree.ray_cast(out * start + Vector((0, 0, level)), -out)[0]
            if hit:
                radii.append(math.hypot(hit.x, hit.y))
        if not radii:
            continue
        radii.sort()
        usual = radii[int(len(radii) * 0.6)]
        sticking_out += sum(r > usual + BAKE_OUTSIDE for r in radii)
        total += len(radii)
        outline.append((usual, height))
    if len(outline) < 2:
        sys.exit("No surface found around the axis. Check --axis.")
    return simplify(fill_grooves(outline, groove), tolerance), sticking_out / total


def build_round(name, outline, segments):
    """Spins the outline into a mesh whose texture wraps once around it."""
    along = [0.0]
    for (r0, z0), (r1, z1) in zip(outline, outline[1:]):
        along.append(along[-1] + max(math.hypot(r1 - r0, z1 - z0), 0.8))
    corner = [2 * math.pi * k / segments for k in range(segments)]
    vertices = [(r * math.cos(a), r * math.sin(a), z) for r, z in outline for a in corner]
    faces, uvs = [], []
    for row in range(len(outline) - 1):
        for k in range(segments):
            nxt = (k + 1) % segments
            below, above = row * segments, (row + 1) * segments
            # Anticlockwise from outside, so the outer wall faces outward.
            faces.append((below + k, below + nxt, above + nxt, above + k))
            for turn, r in ((k, row), (k + 1, row), (k + 1, row + 1), (k, row + 1)):
                uvs.append((0.01 + 0.98 * turn / segments, 0.01 + 0.98 * along[r] / along[-1]))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(vertices, [], faces)
    layer = mesh.uv_layers.new(name="UVMap")
    for i, uv in enumerate(uvs):
        layer.data[i].uv = uv
    built = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(built)
    return built


class Nodes:
    """Short helpers for building a material's maths."""

    def __init__(self, name):
        self.material = bpy.data.materials.new(name)
        self.material.use_nodes = True
        self.tree = self.material.node_tree

    def new(self, kind, **settings):
        node = self.tree.nodes.new(kind)
        for key, value in settings.items():
            setattr(node, key, value)
        return node

    def put(self, value, socket):
        if hasattr(value, "links"):
            self.tree.links.new(value, socket)
        else:
            socket.default_value = value

    def math(self, operation, *values):
        node = self.new("ShaderNodeMath", operation=operation)
        for value, socket in zip(values, node.inputs):
            self.put(value, socket)
        return node.outputs[0]

    def ramp(self, value, start, end, low=0.0, high=1.0):
        node = self.new("ShaderNodeMapRange")
        for x, socket in zip((value, start, end, low, high), node.inputs):
            self.put(x, socket)
        return node.outputs[0]

    def color(self, red, green, blue):
        node = self.new("ShaderNodeCombineColor")
        for x, socket in zip((red, green, blue), node.inputs):
            self.put(x, socket)
        return node.outputs[0]


def surface_maps(outer_radius, accent_depth):
    """A material on the original part that works out each map to bake."""
    n = Nodes("source")
    position = n.new("ShaderNodeTexCoord").outputs["Object"]
    xyz = n.new("ShaderNodeSeparateXYZ")
    n.put(position, xyz.inputs[0])
    radius = n.math("SQRT", n.math("ADD", n.math("MULTIPLY", xyz.outputs[0], xyz.outputs[0]),
                                   n.math("MULTIPLY", xyz.outputs[1], xyz.outputs[1])))
    geometry = n.new("ShaderNodeNewGeometry")
    facing = n.new("ShaderNodeSeparateXYZ")
    n.put(geometry.outputs["True Normal"], facing.inputs[0])
    # Accents are floors of recesses: below the outer surface and facing
    # outward, but not the bore or the flat ends.
    edge = outer_radius - accent_depth
    accent = n.math("MULTIPLY", n.ramp(radius, edge + 0.07, edge - 0.08),
                    n.ramp(radius, outer_radius - 3.2, outer_radius - 3.0))
    accent = n.math("MULTIPLY", accent, n.ramp(n.math("ABSOLUTE", facing.outputs[2]), 0.8, 0.6))

    noise = n.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 0.35
    noise.inputs["Detail"].default_value = 8
    n.put(position, noise.inputs["Vector"])
    noise = noise.outputs[0]
    shade = n.new("ShaderNodeAmbientOcclusion", samples=8)
    shade.inputs["Distance"].default_value = 4
    # The engine reads exactly zero as "no shading", so stay above it.
    shade = n.ramp(shade.outputs["AO"], 0.15, 0.85, 0.05, 1.0)
    # Edges show up where a rounded normal differs from the real one.
    rounded = n.new("ShaderNodeBevel", samples=6)
    rounded.inputs["Radius"].default_value = 0.4
    same = n.new("ShaderNodeVectorMath", operation="DOT_PRODUCT")
    n.put(rounded.outputs[0], same.inputs[0])
    n.put(geometry.outputs["Normal"], same.inputs[1])
    wear = n.math("MULTIPLY", n.ramp(same.outputs["Value"], 0.995, 0.9), n.ramp(noise, 0.45, 0.6))

    kept = n.math("SUBTRACT", 1.0, n.math("MULTIPLY", wear, 0.85))
    main = n.math("MULTIPLY", n.math("SUBTRACT", 1.0, accent), kept)
    metal = n.ramp(noise, 0.3, 0.7, 0.42, 0.62)
    rough = n.math("SUBTRACT", n.ramp(noise, 0.3, 0.7, 0.32, 0.5), n.math("MULTIPLY", wear, 0.12))
    maps = {
        "mask": n.color(main, n.math("MULTIPLY", accent, kept), shade),
        "base": n.color(metal, metal, metal),
        "rough_metal": n.color(1.0, rough, 1.0),
    }
    return n, maps


def bake(original, built, maps_material, maps, size):
    """Bakes each map, and the normals, from the original onto the new shape."""
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    original.data.materials.clear()
    original.data.materials.append(maps_material.material)
    emission = maps_material.new("ShaderNodeEmission")
    output = next(x for x in maps_material.tree.nodes if x.type == "OUTPUT_MATERIAL")
    maps_material.put(emission.outputs[0], output.inputs["Surface"])

    target = Nodes(built.name)
    built.data.materials.append(target.material)
    bpy.ops.object.select_all(action="DESELECT")
    original.select_set(True)
    built.select_set(True)
    bpy.context.view_layer.objects.active = built
    textures = {}
    for name in (*maps, "normal"):
        image = bpy.data.images.new(f"{built.name}_{name}", size, size)
        image.colorspace_settings.name = "sRGB" if name == "base" else "Non-Color"
        textures[name] = target.new("ShaderNodeTexImage", image=image)
        target.tree.nodes.active = textures[name]
        if name in maps:
            maps_material.put(maps[name], emission.inputs["Color"])
        scene.cycles.samples = 8 if name in ("mask", "rough_metal") else 4
        bpy.ops.object.bake(
            type="NORMAL" if name == "normal" else "EMIT",
            use_selected_to_active=True,
            cage_extrusion=BAKE_OUTSIDE,
            max_ray_distance=BAKE_REACH,
            margin=10,
        )

    surface = target.tree.nodes["Principled BSDF"]
    target.put(textures["base"].outputs[0], surface.inputs["Base Color"])
    split = target.new("ShaderNodeSeparateColor")
    target.put(textures["rough_metal"].outputs[0], split.inputs[0])
    target.put(split.outputs[1], surface.inputs["Roughness"])
    target.put(split.outputs[2], surface.inputs["Metallic"])
    normal = target.new("ShaderNodeNormalMap")
    target.put(textures["normal"].outputs[0], normal.inputs["Color"])
    target.put(normal.outputs[0], surface.inputs["Normal"])
    return textures["mask"].image


def main(args: argparse.Namespace) -> None:
    args.out.mkdir(parents=True, exist_ok=True)
    out = args.out.resolve()
    original, length = load_part(args)
    before = sum(len(p.vertices) - 2 for p in original.data.polygons)
    outline, sticking_out = measure_outline(original, length, args.groove, args.tolerance)
    outer = max(r for r, _ in outline)
    if args.kind == "emitter":
        # Turn the open top inward and down, so the player can look into it.
        inside = 12.7 if outer > 13.5 else outer * 0.72
        outline += [(inside, length), (inside, length - min(BORE_DEPTH, length * 0.9))]
        outline.append((0.2, outline[-1][1]))
    elif args.kind == "pommel":
        outline.insert(0, (0.2, 0.0))
    built = build_round(args.name, outline, args.segments)
    for item, angle in ((original, 25), (built, 40)):
        for face in item.data.polygons:
            face.use_smooth = True
        item.data.set_sharp_from_angle(angle=math.radians(angle))

    material, maps = surface_maps(outer, args.accent_depth)
    mask = bake(original, built, material, maps, args.texture_size)
    mask.filepath_raw = str(out / f"{args.name}_mask.png")
    mask.file_format = "PNG"
    mask.save()

    built.data.transform(Matrix.Scale(0.001, 4))
    built["saber_kind"] = args.kind
    built["saber_length"] = length / 1000
    original.select_set(False)
    model = out / f"{args.name}.glb"
    bpy.ops.export_scene.gltf(filepath=str(model), use_selection=True, export_extras=True)
    after = sum(len(p.vertices) - 2 for p in built.data.polygons)
    print(f"{model}: {before} -> {after} triangles, {length:.1f} mm long")
    if sticking_out > 0.02:
        print(f"warning: {sticking_out:.0%} of the surface sticks out past the round body, "
              "so fins or similar pieces are missing. They need modelling separately.")


if __name__ == "__main__":
    main(ARGS)
