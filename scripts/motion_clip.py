"""Films a hanging feeder that swings into a wooden post, in Blender: another
solver (Bullet), another renderer (Cycles), and nothing of Blockloom's. Only
the clip and what somebody could measure on the thing itself come out.

    blender -b -P scripts/motion_clip.py -- OUT_FOLDER ANGLE NAME [PICTURES]

Writes OUT_FOLDER/NAME/0001.png and on, 30 a second. It is held for the first
8 pictures and let go from ANGLE degrees, positive away from the post.
"""

import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

out, angle, name = sys.argv[sys.argv.index("--") + 1:][:3]
rest = sys.argv[sys.argv.index("--") + 1:][3:]
angle, pictures = float(angle), int(rest[0]) if rest else 105
HELD = 8
ARM = 0.6  # From the bolt it hangs on to the middle of the feeder.
TOP = 1.7
# What nobody is told: how lively the two are, and how much the bolt holds.
LIVELY, HOLDS = float(os.environ.get("LIVELY", 0.62)), float(os.environ.get("HOLDS", 0.35))

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def paint(name, color, pattern=None, scale=8.0, other=None, rough=0.7):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    shader = nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = rough
    if not pattern:
        shader.inputs["Base Color"].default_value = (*color, 1)
        return mat
    where = nodes.new("ShaderNodeTexCoord")
    tex = nodes.new(pattern)
    links.new(where.outputs["Object"], tex.inputs["Vector"])
    tex.inputs["Scale"].default_value = scale
    ramp = nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].position = 0.4
    ramp.color_ramp.elements[1].position = 0.6
    ramp.color_ramp.elements[0].color = (*color, 1)
    ramp.color_ramp.elements[1].color = (*(other or color), 1)
    links.new(tex.outputs["Fac"], ramp.inputs["Fac"])
    links.new(ramp.outputs["Color"], shader.inputs["Base Color"])
    return mat


def box(name, size, at, mat):
    bpy.ops.mesh.primitive_cube_add(size=1, location=at)
    own = bpy.context.object
    own.name = name
    own.scale = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    own.data.materials.append(mat)
    return own


wood = paint("wood", (0.25, 0.13, 0.05), "ShaderNodeTexWave", 3.0, (0.42, 0.25, 0.12))
wall = paint("wall", (0.45, 0.5, 0.42), "ShaderNodeTexNoise", 5.0, (0.62, 0.66, 0.55))
red = paint("red", (0.55, 0.06, 0.04))
white = paint("white", (0.85, 0.83, 0.75))
iron = paint("iron", (0.06, 0.06, 0.07), rough=0.4)

box("Wall", (8, 0.1, 5), (0, 1.4, 1.5), wall)
box("Ground", (8, 5, 0.1), (0, 0, -0.05), paint("grass", (0.1, 0.2, 0.05), "ShaderNodeTexNoise", 30.0, (0.2, 0.32, 0.1)))
beam = box("Beam", (1.9, 0.1, 0.1), (0, 0, TOP + 0.1), wood)
box("Leg", (0.1, 0.1, TOP + 0.15), (0.9, 0, (TOP + 0.15) / 2), wood)
# It is hit where the feeder's side meets it, 9 degrees past straight down.
past = math.radians(9)
side = -ARM * math.sin(past) - 0.13 * math.cos(past)
post = box("Post", (0.12, 0.3, TOP - 0.62), (side - 0.075, 0, (TOP - 0.62) / 2), wood)

feeder = box("Feeder", (0.26, 0.26, 0.3), (0, 0, TOP - ARM), red)
extras = [
    box("Roof", (0.34, 0.34, 0.04), (0, 0, TOP - ARM + 0.17), white),
    box("Window", (0.13, 0.02, 0.13), (0.02, -0.13, TOP - ARM + 0.02), white),
    box("Hole", (0.06, 0.03, 0.06), (0.035, -0.135, TOP - ARM + 0.035), iron),
    box("Rod", (0.018, 0.018, ARM - 0.15), (0, 0, TOP - (ARM - 0.15) / 2), iron),
]
bpy.ops.mesh.primitive_cylinder_add(radius=0.03, depth=0.16, location=(0, 0, TOP), rotation=(math.pi / 2, 0, 0))
bolt = bpy.context.object
bolt.data.materials.append(white)
for part in extras:
    part.parent = feeder
    part.matrix_parent_inverse = feeder.matrix_world.inverted()

bpy.ops.rigidbody.world_add()
world = scene.rigidbody_world
world.substeps_per_frame, world.solver_iterations = 20, 50
world.collection = bpy.data.collections.new("Bodies")
for own, kind in [(post, "PASSIVE"), (beam, "PASSIVE"), (feeder, "ACTIVE")]:
    world.collection.objects.link(own)
    own.rigid_body.type = kind
    own.rigid_body.collision_shape = "BOX"
    own.rigid_body.restitution = math.sqrt(LIVELY)
    own.rigid_body.friction = 0.3
    own.rigid_body.use_margin, own.rigid_body.collision_margin = True, 0.001
body = feeder.rigid_body
body.mass, body.linear_damping, body.angular_damping = 1.8, 0.0, HOLDS
body.use_deactivation = False

hook = bpy.data.objects.new("Hinge", None)
hook.location = (0, 0, TOP)
hook.rotation_euler = (math.pi / 2, 0, 0)
scene.collection.objects.link(hook)
world.constraints = bpy.data.collections.new("Joints")
world.constraints.objects.link(hook)
joint = hook.rigid_body_constraint
joint.type, joint.object1, joint.object2 = "HINGE", beam, feeder
joint.disable_collisions = True

# Held turned for a moment, and then let go.
turn = Matrix.Translation((0, 0, TOP)) @ Matrix.Rotation(-math.radians(angle), 4, "Y") @ Matrix.Translation((0, 0, -TOP))
feeder.matrix_world = turn @ feeder.matrix_world
for frame, held in [(1, True), (HELD, True), (HELD + 1, False)]:
    body.kinematic = held
    body.keyframe_insert("kinematic", frame=frame)

sun = bpy.data.lights.new("Sun", "SUN")
sun.energy, sun.angle = 3.0, 0.1
light = bpy.data.objects.new("Sun", sun)
light.rotation_euler = (math.radians(50), math.radians(15), math.radians(20))
scene.collection.objects.link(light)
scene.world = bpy.data.worlds.new("Sky")
scene.world.use_nodes = True
scene.world.node_tree.nodes["Background"].inputs[0].default_value = (0.6, 0.7, 0.9, 1)
scene.world.node_tree.nodes["Background"].inputs[1].default_value = 0.6

lens = bpy.data.cameras.new("Camera")
lens.lens = 50
camera = bpy.data.objects.new("Camera", lens)
camera.location = (0.05, -4.6, 1.15)
camera.rotation_euler = (math.radians(90), 0, 0)
scene.collection.objects.link(camera)
scene.camera = camera

scene.render.engine = "CYCLES"
scene.cycles.device, scene.cycles.samples = "CPU", 16
scene.cycles.use_denoising = False
scene.cycles.max_bounces = 3
scene.render.use_motion_blur, scene.render.motion_blur_shutter = True, 0.2
scene.render.resolution_x, scene.render.resolution_y = 640, 480
scene.render.fps = 30
scene.frame_start, scene.frame_end = 1, pictures
world.point_cache.frame_start, world.point_cache.frame_end = 1, pictures
bpy.ops.ptcache.bake_all(bake=True)

# The truth goes beside the pictures, for whoever checks afterwards.
folder = os.path.join(os.path.abspath(out), name)
os.makedirs(folder, exist_ok=True)
with open(folder + ".truth.csv", "w") as text:
    text.write("picture,turn\n")
    for frame in range(1, pictures + 1):
        scene.frame_set(frame)
        at = feeder.evaluated_get(bpy.context.evaluated_depsgraph_get()).matrix_world @ Vector((0, 0, 0))
        text.write(f"{frame - 1},{math.degrees(math.atan2(at.x, TOP - at.z)):.4f}\n")
if os.environ.get("TRUTH_ONLY") is None:
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = os.path.join(folder, "####")
    bpy.ops.render.render(animation=True)
