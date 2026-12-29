#!/usr/bin/env python3
"""Turn a 3D-print lightsaber part (STL) into a light, textured game model.

Print models have up to hundreds of thousands of triangles, no colours and no
texture coordinates. A round part is rebuilt from its outline, measured at
each height. Any other part, such as one with claws, a crossguard or flat
sides, is thinned out as it is. The fine detail is baked into textures either
way. See issue #174.

It writes two files per part:

  NAME.glb       the model, with neutral bare-metal textures and a normal map
  NAME_mask.png  which area each spot belongs to, so players can pick colours:
                 red = main body, green = recessed accents, blue = shading.
                 This is the layout `UberHueable` reads (`paletteMaskMap`).
                 Worn edges are in neither area, so bare metal shows there.

The lower joint of each part sits at the origin and the part points up (+Y), in
metres. `saber_length` in the glTF node's extras is the height at which the
next part goes: pommel, shroud, then emitter.

Needs Blender's Python module, whose version must match the Python version:

  pip install bpy
  python3 scripts/convert-saber-part.py emitter Emitter.STL --out converted

Only convert models whose licence allows changing and sharing them, and record
the author and licence. Check every result by eye.
"""

from __future__ import annotations

import argparse
import math
import sys
import zlib
from pathlib import Path

# S.A.B.E.R. parts lock together with a tab this long (mm), hidden once built.
LOCKING_TAB = 12.7
# Outer radius where S.A.B.E.R. parts meet (mm).
JOINT_RADIUS = 17.78
# How deep an emitter's bore is modelled (mm). The blade hides the rest.
BORE_DEPTH = 30.0
# Baking looks for the original surface from this far outside the simplified
# one, over this distance (mm). A free shape follows the original more closely,
# and looking further would find the far side of a thin claw.
BAKE_OUTSIDE = {"round": 0.9, "free": 0.4}
BAKE_REACH = {"round": 5.0, "free": 1.6}
# A part is round when no more than this share of its surface is out of reach
# of its outline, or rises above it.
ROUND_LIMIT = 0.02
# Small openings are fine on a round part, up to this share.
ROUND_OPENINGS = 0.075
# Flat sides and lopsided grooves rise this far above the outline (mm).
ROUND_BUMP = 0.4
# How much shape to keep. Ring grooves narrower than `groove` (mm) are left to
# the textures, and the outline may stray by `tolerance` (mm). `triangles` is
# the most a free shape starts with, before its hidden faces go.
DETAIL = {
    "high": {"segments": 32, "texture_size": 1024, "groove": 0.0, "tolerance": 0.12,
             "triangles": 5000},
    # Closer to SWTOR's own hilts: about 1,200 triangles for a round hilt.
    "low": {"segments": 32, "texture_size": 512, "groove": 5.0, "tolerance": 0.12,
            "triangles": 1800},
}

# Scratches are drawn on a sheet that wraps once around the hilt and repeats
# along it: how many there are, and the sheet's height (mm) and pixels per mm.
SCRATCHES = 43
SCRATCH_SHEET = 120.0
SCRATCH_PIXELS = 16


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("kind", choices=("emitter", "shroud", "pommel", "connector"))
    parser.add_argument("stl", type=Path, help="the part, in millimetres")
    parser.add_argument("--out", type=Path, default=Path("."), help="output folder")
    parser.add_argument("--name", help="output name (default: the kind)")
    parser.add_argument("--axis", choices="xyz", default="y", help="the hilt's long axis")
    parser.add_argument("--flip", action="store_true", help="the blade end points down")
    parser.add_argument("--trim-top", type=float, help="hidden length to drop at the blade end (mm)")
    parser.add_argument("--trim-bottom", type=float, help="the same at the other end")
    parser.add_argument("--overlap", type=float, default=0.0,
                        help="how far the part hangs down over the one below it (mm)")
    parser.add_argument("--overlap-top", type=float, default=0.0,
                        help="how much of a shroud's top is open at the side and needs a "
                             "plain wall inside, or how far an "
                             "emitter's guard goes past where the blade starts (mm)")
    parser.add_argument("--accent-depth", type=float, default=0.4,
                        help="how far below the outer surface an accent starts (mm)")
    parser.add_argument("--accent-raised", action="store_true",
                        help="pieces that stick out, such as claws, are accents too")
    parser.add_argument("--weathering", type=float, default=1.0,
                        help="strength of the painted grime, scratches and worn edges, 0 to 1")
    parser.add_argument("--weave", choices=("none", "main", "accent"), default="none",
                        help="paint a cord wrap on this area, for a sword-style grip")
    parser.add_argument("--shape", choices=("auto", "round", "free"), default="auto",
                        help="how to rebuild the part (default: round if it is round)")
    parser.add_argument("--triangles", type=int,
                        help="limit for a free shape (default: from --detail)")
    parser.add_argument("--detail", choices=DETAIL, default="high",
                        help="low draws narrow grooves in the textures instead of the shape, "
                             "closer to SWTOR's own hilts (default: high)")
    parser.add_argument("--segments", type=int, help="sides around the hilt (default: from --detail)")
    parser.add_argument("--texture-size", type=int, help="pixels (default: from --detail)")
    args = parser.parse_args()
    detail = DETAIL[args.detail]
    args.groove, args.tolerance = detail["groove"], detail["tolerance"]
    args.segments = detail["segments"] if args.segments is None else args.segments
    args.triangles = detail["triangles"] if args.triangles is None else args.triangles
    args.texture_size = detail["texture_size"] if args.texture_size is None else args.texture_size
    if args.trim_top is None:
        args.trim_top = LOCKING_TAB if args.kind in ("pommel", "connector") else 0.0
    if args.trim_bottom is None:
        # What joins two hilts has a tab at both ends.
        args.trim_bottom = LOCKING_TAB if args.kind == "connector" else 0.0
    if args.segments < 3:
        parser.error("--segments must be at least 3")
    if not args.stl.is_file():
        parser.error(f"no such file: {args.stl}")
    if not 0 <= args.weathering <= 1:
        parser.error("--weathering goes from 0 to 1")
    if args.overlap < 0 or args.overlap_top < 0:
        parser.error("overlaps cannot be negative")
    if args.overlap_top and args.kind not in ("shroud", "emitter"):
        parser.error("--overlap-top is for shrouds and emitters")
    if (args.overlap or args.overlap_top) and args.shape == "round":
        parser.error("--overlap and --overlap-top need a free shape")
    args.name = args.name or args.kind
    return args


# Read the arguments before the slow import, so --help works without Blender.
ARGS = parse_args() if __name__ == "__main__" else None

try:
    import bpy
    import bmesh
    from mathutils import Matrix, Vector
    from mathutils.bvhtree import BVHTree
except ImportError:
    sys.exit("Blender's Python module is missing. Install it with: pip install bpy")


def load_part(args: argparse.Namespace):
    """Loads the STL standing on Z, centred, with its lower joint at 0."""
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
    bottom, top = min(p.z for p in points), max(p.z for p in points)
    # The joint is round and centred on the hilt, even when claws are not.
    floor = bottom + args.trim_bottom + args.overlap
    joint = top if args.kind == "pommel" else floor
    ring = [p for p in points if abs(p.z - joint) < 0.05]
    if not ring:
        sys.exit("No joint found at the end of the part. Check --overlap and the trims.")
    centre = [(min(p[i] for p in ring) + max(p[i] for p in ring)) / 2 for i in range(2)]
    part.data.transform(Matrix.Translation((-centre[0], -centre[1], -floor)))
    # The next part goes at the joint, not at the end of what wraps around it.
    length = top - floor - args.trim_top - args.overlap_top
    if length <= 0:
        sys.exit("The trims and overlaps are longer than the part.")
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
    return [(f if f - r < BAKE_REACH["round"] - 0.5 else r, z) for f, (r, z) in zip(filled, outline)]


def measure_outline(part, length, groove, tolerance, step=0.2, rays=72):
    """The part's usual radius at each height, and how much of it does not fit."""
    tree = BVHTree.FromObject(part, bpy.context.evaluated_depsgraph_get())
    start = max(part.dimensions) * 2
    steps = max(int(length / step), 1)
    outline, misfits, openings, total = [], 0, 0, 0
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
        openings += rays - len(radii)
        misfits += sum(
            not usual - BAKE_REACH["round"] + 0.5 < r < usual + ROUND_BUMP for r in radii)
        total += rays
        outline.append((usual, height))
    if len(outline) < 2:
        sys.exit("No surface found around the axis. Check --axis.")
    # Openings count only past the few that a round part may have.
    misfit = max(misfits, openings - ROUND_OPENINGS * total) / total
    return simplify(fill_grooves(outline, groove), tolerance), misfit


def open_at_top(part, length, rays=72):
    """Whether the wall just below the top has a gap, where a joint never does."""
    tree = BVHTree.FromObject(part, bpy.context.evaluated_depsgraph_get())
    start = max(part.dimensions) * 2
    for k in range(rays):
        angle = 2 * math.pi * (k + 0.37) / rays
        out = Vector((math.cos(angle), math.sin(angle), 0))
        hit = tree.ray_cast(out * start + Vector((0, 0, length - 0.5)), -out)[0]
        if hit is None or hit.dot(out) <= 0:
            return True
    return False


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


def narrowest(outline, low, high):
    """The smallest radius of the outline between two heights."""
    radii = [r for r, z in outline if low <= z <= high]
    for (r0, z0), (r1, z1) in zip(outline, outline[1:]):
        for z in (low, high):
            if z0 < z1 and z0 <= z <= z1:
                radii.append(r0 + (r1 - r0) * (z - z0) / (z1 - z0))
    return min(radii)


def add_backing(part, outline, smallest):
    """Puts a dark tube behind a round part's openings.

    Without it the baking finds nothing there, and fills them with the colours
    around them.
    """
    # It follows the narrowest point nearby, or it would poke out of thin discs.
    bottom, top = outline[0][1], outline[-1][1]
    heights = [bottom + (top - bottom) * k / 100 for k in range(101)]
    path = [(max(narrowest(outline, z - 4, z + 4) - 3.5, smallest), z) for z in heights]
    tube = build_round("backing", path, 48)
    marks = tube.data.attributes.new("opening", "FLOAT", "POINT")
    marks.data.foreach_set("value", [1.0] * len(marks.data))
    bpy.ops.object.select_all(action="DESELECT")
    tube.select_set(True)
    part.select_set(True)
    bpy.context.view_layer.objects.active = part
    bpy.ops.object.join()


def build_free(name, part, length, overlap, overlap_top, kind, triangles):
    """Thins out the part as it is, and drops what a built hilt hides."""
    mesh = part.data.copy()
    built = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(built)
    work = bmesh.new()
    work.from_mesh(mesh)
    bmesh.ops.remove_doubles(work, verts=work.verts, dist=0.001)
    for height, up in ((-overlap, -1), (length + overlap_top, 1)):
        bmesh.ops.bisect_plane(work, geom=work.verts[:] + work.edges[:] + work.faces[:],
                               plane_co=(0, 0, height), plane_no=(0, 0, up), clear_outer=True)
    bmesh.ops.triangulate(work, faces=work.faces)
    work.to_mesh(mesh)
    count = len(work.faces)
    work.free()
    bpy.ops.object.select_all(action="DESELECT")
    bpy.context.view_layer.objects.active = built
    built.select_set(True)
    if count > triangles:
        thin = built.modifiers.new("thin", "DECIMATE")
        thin.ratio = triangles / count
        bpy.ops.object.modifier_apply(modifier="thin")

    # The neighbouring parts, as discs that close the joints.
    vertices = [v.co.copy() for v in mesh.vertices]
    faces = [tuple(p.vertices) for p in mesh.polygons]
    ends = {"emitter": (0.05,), "pommel": (length - 0.05,)}.get(kind, (0.05, length - 0.05))
    for height in ends:
        first = len(vertices)
        vertices += [Vector((JOINT_RADIUS * math.cos(math.tau * k / 24), JOINT_RADIUS * math.sin(math.tau * k / 24), height))
                     for k in range(24)]
        faces.append(tuple(range(first, first + 24)))
    if overlap_top and kind == "shroud":
        # The wall that `add_wall` puts inside the open top.
        low = len(vertices)
        for height in (length, length + overlap_top):
            vertices += [Vector(((JOINT_RADIUS - 0.1) * math.cos(math.tau * k / 24),
                                 (JOINT_RADIUS - 0.1) * math.sin(math.tau * k / 24), height))
                         for k in range(24)]
        faces += [(low + k, low + (k + 1) % 24, low + 24 + (k + 1) % 24, low + 24 + k)
                  for k in range(24)]
        faces.append(tuple(range(low + 24, low + 48)))
    tree = BVHTree.FromPolygons(vertices, faces)
    views = []
    for i in range(128):
        z = 1 - 2 * (i + 0.5) / 128
        turn = i * math.pi * (3 - math.sqrt(5))
        views.append(Vector((math.sqrt(1 - z * z) * math.cos(turn), math.sqrt(1 - z * z) * math.sin(turn), z)))

    def seen(face):
        middle = face.calc_center_median()
        for spot in (middle, *(middle.lerp(v.co, 0.8) for v in face.verts)):
            start = spot + face.normal * 0.02
            for view in views:
                if view.dot(face.normal) > 0.02 and tree.ray_cast(start, view)[0] is None:
                    return True
        return False

    work = bmesh.new()
    work.from_mesh(mesh)
    bmesh.ops.delete(work, geom=[f for f in work.faces if not seen(f)], context="FACES")
    work.to_mesh(mesh)
    work.free()
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.smart_project(angle_limit=math.radians(60), island_margin=0.006)
    bpy.ops.object.mode_set(mode="OBJECT")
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


def scratch_sheet(seed):
    """Draws thin, slightly curved scratches at any angle, 0 to 1."""
    import numpy as np

    rng = np.random.default_rng(seed)
    around = math.tau * JOINT_RADIUS
    width, height = round(around * SCRATCH_PIXELS), round(SCRATCH_SHEET * SCRATCH_PIXELS)
    sheet = np.zeros((height, width), dtype=np.float32)
    reach = np.arange(-8, 9)
    for _ in range(SCRATCHES):
        # Most are short, a few are long.
        length = min(4.0 + rng.exponential(5.0), 24.0)
        steps = int(length * SCRATCH_PIXELS)
        t = np.linspace(0, 1, steps)
        heading = rng.uniform(0, math.pi) + rng.uniform(-0.35, 0.35) * (t - 0.5)
        x = rng.uniform(0, width) + np.cumsum(np.cos(heading))
        y = rng.uniform(0, height) + np.cumsum(np.sin(heading))
        # Thin and faint at both ends.
        taper = np.sin(math.pi * t) ** 0.5
        half = rng.uniform(0.16, 0.26) * SCRATCH_PIXELS * (0.5 + 0.5 * taper)
        strength = rng.uniform(0.5, 1.0) * taper
        for px, py, h, v in zip(x, y, half, strength):
            columns, rows = int(px) + reach, int(py) + reach
            far = np.hypot(columns[None, :] - px, rows[:, None] - py)
            spot = np.ix_(rows % height, columns % width)
            sheet[spot] = np.maximum(sheet[spot], v * np.clip(h + 0.5 - far, 0, 1))
    return sheet


def scratch_marks(n, xyz, radius, normal, seed):
    """The scratches, wrapped around the part, 0 to 1."""
    import numpy as np

    sheet = scratch_sheet(seed)
    height, width = sheet.shape
    image = bpy.data.images.new("scratches", width, height, float_buffer=True)
    image.colorspace_settings.name = "Non-Color"
    image.pixels.foreach_set(np.repeat(sheet.ravel(), 4))
    image.update()
    turn = n.math("ARCTAN2", xyz.outputs[1], xyz.outputs[0])
    place = n.new("ShaderNodeCombineXYZ")
    n.put(n.math("MULTIPLY", turn, 1 / math.tau), place.inputs[0])
    n.put(n.math("MULTIPLY", xyz.outputs[2], 1 / SCRATCH_SHEET), place.inputs[1])
    texture = n.new("ShaderNodeTexImage", image=image)
    n.put(place.outputs[0], texture.inputs["Vector"])
    # Only on faces that look outward: the wrapped sheet smears on the rest.
    split = n.new("ShaderNodeSeparateXYZ")
    n.put(normal, split.inputs[0])
    outward = n.math("DIVIDE", n.math("ADD", n.math("MULTIPLY", split.outputs[0], xyz.outputs[0]),
                                      n.math("MULTIPLY", split.outputs[1], xyz.outputs[1])),
                     n.math("MAXIMUM", radius, 0.01))
    return n.math("MULTIPLY", texture.outputs[0], n.ramp(outward, 0.45, 0.7))


def surface_maps(outer_radius, length, accent_depth, accent_raised, weathering, weave, seed=0):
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
    if accent_raised:
        accent = n.math("MAXIMUM", accent, n.ramp(radius, outer_radius + 0.2, outer_radius + 0.35))

    def noise(scale, stretch=(1, 1, 1), detail=8):
        """Noise in the part's own space. A small stretch draws it out."""
        spread = n.new("ShaderNodeVectorMath", operation="MULTIPLY")
        n.put(position, spread.inputs[0])
        spread.inputs[1].default_value = stretch
        texture = n.new("ShaderNodeTexNoise")
        texture.inputs["Scale"].default_value = scale
        texture.inputs["Detail"].default_value = detail
        n.put(spread.outputs[0], texture.inputs["Vector"])
        return texture.outputs[0]

    def openness(distance):
        """1 on open surfaces, lower in recesses up to about this size (mm)."""
        node = n.new("ShaderNodeAmbientOcclusion", samples=4)
        node.inputs["Distance"].default_value = distance
        return node.outputs["AO"]

    def scaled(value, amount):
        return n.math("MULTIPLY", value, amount)

    def less(value, amount=1.0):
        return n.math("SUBTRACT", 1.0, scaled(value, amount))

    # SWTOR paints most of a hilt's detail: near-black grooves, bright worn
    # edges, fine lathe lines, scratches and grime.
    patches = noise(0.12)
    brushed = noise(1.0, (0.12, 0.12, 3.0), 3)
    scratches = scratch_marks(n, xyz, radius, geometry.outputs["Normal"], seed)
    narrow, wide = openness(1.5), openness(7)
    shade = scaled(n.ramp(narrow, 0.4, 0.85, 0.08, 1.0), n.ramp(wide, 0.2, 0.8, 0.5, 1.0))
    grime = scaled(n.ramp(wide, 0.95, 0.55), n.ramp(patches, 0.35, 0.6))
    stains = n.ramp(patches, 0.5, 0.75)

    # Edges show up where a rounded normal differs from the real one. Those at
    # the bottom of a groove collect dirt instead of wearing bright.
    rounded = n.new("ShaderNodeBevel", samples=4)
    rounded.inputs["Radius"].default_value = 0.6
    same = n.new("ShaderNodeVectorMath", operation="DOT_PRODUCT")
    n.put(rounded.outputs[0], same.inputs[0])
    n.put(geometry.outputs["Normal"], same.inputs[1])
    edges = scaled(n.ramp(same.outputs["Value"], 0.997, 0.95), n.ramp(narrow, 0.7, 0.9))
    wear = scaled(edges, n.ramp(patches, 0.35, 0.55, 0.7, 1.0))
    wear = scaled(n.math("MAXIMUM", wear, scaled(scratches, 0.65)), weathering)

    shade = scaled(shade, less(grime, 0.6 * weathering))
    shade = scaled(shade, less(stains, 0.16 * weathering))
    shade = scaled(shade, n.ramp(brushed, 0.3, 0.7, 1 - 0.16 * weathering, 1.0))
    # Small pits and specks, so that wide plain areas are not empty.
    specks = scaled(n.ramp(noise(1.1, detail=2), 0.66, 0.72), n.ramp(patches, 0.4, 0.55))
    shade = scaled(shade, less(specks, 0.35 * weathering))
    height = n.math("ADD", scaled(brushed, 0.012 * weathering),
                    n.math("ADD", scaled(scratches, -0.05 * weathering),
                                  scaled(specks, -0.05 * weathering)))
    if weave != "none":
        # 80 cords around the hilt, each about 1.4 mm wide, on the slant.
        turn = n.math("ARCTAN2", xyz.outputs[1], xyz.outputs[0])
        slant = n.math("ADD", scaled(turn, 40.0), scaled(xyz.outputs[2], math.pi / 1.4))
        cord = n.math("ABSOLUTE", n.math("SINE", slant))
        area = accent if weave == "accent" else less(accent)
        shade = scaled(shade, less(scaled(area, n.ramp(cord, 0.75, 0.0)), 0.7))
        height = n.math("ADD", height, scaled(scaled(area, cord), 0.35))
        wear = scaled(wear, less(area, 0.7))
    # A dark seam where this part meets the next.
    ends = n.math("MINIMUM", n.math("ABSOLUTE", xyz.outputs[2]),
                  n.math("ABSOLUTE", n.math("SUBTRACT", xyz.outputs[2], length)))
    shade = scaled(shade, n.ramp(ends, 0.2, 1.3, 0.25, 1.0))
    opening = n.new("ShaderNodeAttribute", attribute_name="opening").outputs["Fac"]
    shade = scaled(shade, less(opening, 0.95))
    # The engine reads exactly zero as "no shading", so stay above it.
    shade = n.math("MAXIMUM", shade, 0.03)

    kept = less(wear, 0.9)
    main = scaled(less(accent), kept)
    metal = n.math("ADD", n.ramp(patches, 0.3, 0.7, 0.36, 0.5), scaled(wear, 0.45))
    rough = n.math("ADD", n.ramp(brushed, 0.3, 0.7, 0.3, 0.48), scaled(grime, 0.3 * weathering))
    rough = n.math("ADD", rough, scaled(stains, 0.15 * weathering))
    rough = n.math("SUBTRACT", rough, scaled(wear, 0.15))
    maps = {
        "mask": n.color(main, scaled(accent, kept), shade),
        "base": n.color(metal, metal, metal),
        "rough_metal": n.color(1.0, rough, 1.0),
    }
    # The fine lines and cords also go in the normal map, to catch the light.
    bump = n.new("ShaderNodeBump")
    bump.inputs["Distance"].default_value = 1.0
    n.put(height, bump.inputs["Height"])
    relief = n.new("ShaderNodeBsdfDiffuse")
    n.put(bump.outputs[0], relief.inputs["Normal"])
    return n, maps, relief.outputs[0]


def bake(original, built, maps_material, maps, relief, size, shape):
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
        else:
            maps_material.put(relief, output.inputs["Surface"])
        scene.cycles.samples = 8
        bpy.ops.object.bake(
            type="NORMAL" if name == "normal" else "EMIT",
            use_selected_to_active=True,
            cage_extrusion=BAKE_OUTSIDE[shape],
            max_ray_distance=BAKE_REACH[shape],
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


def add_wall(built, mask, low, high):
    """Puts a plain round wall inside a shroud's open top, from `low` to `high`
    (m), so no one looks through it. The next part stands on the shroud."""
    import numpy as np

    # Its texture is the evenest square of the main area that is not in shade.
    size, side = mask.size[0], 8
    red = np.empty(size * size * 4, dtype=np.float32)
    mask.pixels.foreach_get(red)
    red = red.reshape(size, size, 4)
    end = size // side * side
    squares = red[:end, :end, :3].reshape(size // side, side, size // side, side, 3)
    good = (squares[..., 0].min(axis=(1, 3)) > 0.9) & (squares[..., 2].min(axis=(1, 3)) > 0.8)
    spread = squares.std(axis=(1, 3)).sum(axis=2) + ~good * 9
    row, column = np.unravel_index(spread.argmin(), spread.shape)
    work = bmesh.new()
    work.from_mesh(built.data)
    uv = work.loops.layers.uv.active
    radius, sides = (JOINT_RADIUS - 0.1) / 1000, 24
    rings = [[work.verts.new((radius * math.cos(math.tau * k / sides), radius * math.sin(math.tau * k / sides), z))
              for k in range(sides)] for z in (low, high)]
    for k in range(sides):
        n = (k + 1) % sides
        face = work.faces.new((rings[0][k], rings[0][n], rings[1][n], rings[1][k]))
        face.smooth = True
        for loop, (u, v) in zip(face.loops, ((k, 0), (k + 1, 0), (k + 1, 1), (k, 1))):
            loop[uv].uv = ((column * side + 1 + u / sides * (side - 2)) / size,
                           (row * side + 1 + v * (side - 2)) / size)
    work.to_mesh(built.data)
    work.free()


def main(args: argparse.Namespace) -> None:
    args.out.mkdir(parents=True, exist_ok=True)
    out = args.out.resolve()
    original, length = load_part(args)
    before = sum(len(p.vertices) - 2 for p in original.data.polygons)
    wraps = args.kind == "shroud" and not args.overlap_top and open_at_top(original, length)
    outline, misfit = measure_outline(original, length, args.groove, args.tolerance)
    shape = args.shape
    if shape == "auto":
        shape = "free" if misfit > ROUND_LIMIT or args.overlap or args.overlap_top else "round"
    if shape == "free":
        # Every S.A.B.E.R. joint is this wide, whatever sticks out elsewhere.
        outer = JOINT_RADIUS
        built = build_free(args.name, original, length, args.overlap, args.overlap_top,
                           args.kind, args.triangles)
    else:
        outer = max(r for r, _ in outline)
        # An emitter's backing stays inside its wall, clear of the bore.
        add_backing(original, outline, 13.2 if args.kind == "emitter" else 1.0)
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

    material, maps, relief = surface_maps(
        outer, length + args.overlap_top, args.accent_depth, args.accent_raised, args.weathering, args.weave,
        zlib.crc32(args.name.encode()))
    mask = bake(original, built, material, maps, relief, args.texture_size, shape)
    mask.filepath_raw = str(out / f"{args.name}_mask.png")
    mask.file_format = "PNG"
    mask.save()

    built.data.transform(Matrix.Scale(0.001, 4))
    built["saber_kind"] = args.kind
    if args.kind == "shroud" and args.overlap_top:
        add_wall(built, mask, length / 1000, (length + args.overlap_top) / 1000)
        length += args.overlap_top
    built["saber_length"] = length / 1000
    original.select_set(False)
    model = out / f"{args.name}.glb"
    bpy.ops.export_scene.gltf(filepath=str(model), use_selection=True, export_extras=True)
    after = sum(len(p.vertices) - 2 for p in built.data.polygons)
    print(f"{model}: {shape} shape, {before} -> {after} triangles, {length:.1f} mm long")
    if shape == "round" and misfit > ROUND_LIMIT:
        print(f"warning: {misfit:.0%} of the surface does not fit a round shape. "
              "Try --shape free.")
    if wraps:
        print("warning: the top end is not a full ring. If its side is open, give the "
              "height of the opening with --overlap-top.")


if __name__ == "__main__":
    main(ARGS)
