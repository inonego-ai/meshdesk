"""The part of meshdesk that runs inside Blender: it reads objects from .blend files and writes the result back.

blend.rs starts it with a folder: the request is in request.json, arrays come and go as .npz, and the answer (or the
reason for refusing) goes to reply.json.
"""
import functools
import hashlib
import json
import os
import sys

import bpy
import numpy as np

COLORS = "meshdesk_regions"


class Refused(Exception):
    pass


def asked(operator, **given):
    """Run an operator on a file; what Blender says against it is a refusal, not a fault of this script."""
    try:
        operator(**given)
    except RuntimeError as error:
        raise Refused(str(error).strip().removeprefix("Error: ")) from error


def save_file(out):
    asked(bpy.ops.wm.save_as_mainfile, filepath=out, copy=True)


def open_file(blend):
    if not os.path.exists(blend):
        raise Refused("no file %s" % blend)
    asked(bpy.ops.wm.open_mainfile, filepath=blend)
    place.cache_clear()
    # A file saved in edit mode keeps the mesh in the edit buffer; read and write the real data.
    active = bpy.context.view_layer.objects.active
    if active and active.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")


def mesh_object(name):
    obj = bpy.data.objects.get(name)
    if obj is None or obj.type != "MESH":
        meshes = [o.name for o in bpy.data.objects if o.type == "MESH"]
        raise Refused("no mesh object '%s'; meshes in the file: %s" % (name, ", ".join(meshes)))
    return obj


def read(items, name, width=1, kind=int):
    out = np.empty(len(items) * width, kind)
    items.foreach_get(name, out)
    return out.reshape(-1, width) if width > 1 else out


def named_objects(names):
    """The mesh objects of a list of names with commas between them, or the one whose name has commas itself."""
    if names in bpy.data.objects:
        return [mesh_object(names)]
    return [mesh_object(name.strip()) for name in names.split(",") if name.strip()] or [mesh_object(names)]


def own_objects(names):
    """The objects the session is about. Their meshes have to be in this file: Blender saves no change of a linked
    one."""
    found = named_objects(names)
    if len({obj.data for obj in found}) < len(found):
        raise Refused("two of the objects %s have the same mesh; name one of them" % names)
    for obj in found:
        if obj.data.library:
            raise Refused("the mesh of %s is linked from %s; open that file" % (obj.name, obj.data.library.filepath))
    return found


@functools.cache
def place(obj):
    """The matrix from the object to the world. `matrix_world` is only right for objects that Blender evaluates, so one
    that is hidden or in another scene is evaluated here, in a scene of its own."""
    scene, hidden = bpy.data.scenes.new("meshdesk"), obj.hide_viewport
    scene.frame_set(bpy.context.scene.frame_current)
    scene.collection.objects.link(obj)
    obj.hide_viewport = False
    layer = scene.view_layers[0]
    layer.update()
    matrix = np.array(obj.evaluated_get(layer.depsgraph).matrix_world)
    obj.hide_viewport = hidden
    bpy.data.scenes.remove(scene)
    return matrix


def world(obj):
    matrix = place(obj)
    return read(obj.data.vertices, "co", 3, float) @ matrix[:3, :3].T + matrix[:3, 3]


def wound(corners, ends, obj):
    """Faces as they are wound in the world, or back: an object with a negative scale turns them over."""
    if np.linalg.det(place(obj)[:3, :3]) > 0:
        return corners
    sizes = np.diff(ends, prepend=0)
    return corners[np.repeat(2 * ends - sizes - 1, sizes) - np.arange(len(corners))]


def mirror_of(obj):
    """What the first mirror modifier does, in world space, or why it cannot be used."""
    found = [m for m in obj.modifiers if m.type == "MIRROR" and m.show_viewport]
    if not found:
        return None
    mirror = found[0]
    axes = [k for k in range(3) if mirror.use_axis[k]]
    if len(found) > 1 or len(axes) != 1:
        return {"unusable": "it mirrors more than once"}
    if any(mirror.use_bisect_axis):
        return {"unusable": "it cuts the mesh"}
    plane = place(mirror.mirror_object or obj)
    normal = plane[:3, axes[0]] / np.linalg.norm(plane[:3, axes[0]])
    axis = int(np.abs(normal).argmax())
    if abs(normal[axis]) < 1 - 1e-6:
        return {"unusable": "its plane is turned"}
    scale = np.linalg.norm(place(obj)[:3, :3], axis=0).max()
    merge = mirror.merge_threshold * scale if mirror.use_mirror_merge else 0.0
    return {"name": mirror.name, "axis": axis, "origin": float(plane[axis, 3]), "merge": float(merge)}


def seams_of(me):
    return read(me.edges, "vertices", 2)[read(me.edges, "use_seam", kind=bool)]


def prints_of(obj):
    """Stand for what the session has from the file: the form with its place and mirror, and the seams."""
    def of(*parts):
        found = hashlib.sha256()
        for part in parts:
            found.update(b"%d " % len(part) + part.tobytes())
        return found.hexdigest()

    me = obj.data
    mirror = np.frombuffer(json.dumps(mirror_of(obj)).encode(), np.uint8)
    form = of(read(me.vertices, "co", 3, np.float32), read(me.loops, "vertex_index"), read(me.polygons, "loop_total"),
              place(obj), mirror)
    return {"form": form, "seams": of(seams_of(me))}


def same_objects(request, *parts):
    """The objects the session was read from, or a refusal when one of these parts is not as it was."""
    open_file(request["blend"])
    found = [mesh_object(part["object"]) for part in request["parts"]]
    for obj, part in zip(found, request["parts"]):
        prints = prints_of(obj)
        changed = [name for name in parts if prints[name] != part["prints"][name]]
        if changed:
            raise Refused("the %s of %s changed in %s since it was opened, and saving would undo that; open it again in "
                          "a new folder" % (" and the ".join(changed), obj.name, request["blend"]))
    return found


def new_object(name, blend):
    """Whether the file can have an object of that name; Blender would give another one without a word."""
    if name in bpy.data.objects:
        raise Refused("there already is an object %s in %s; --object opens it" % (name, blend))
    obj = bpy.data.objects.new(name, None)
    given = obj.name
    bpy.data.objects.remove(obj)
    if given != name:
        raise Refused("Blender cannot give an object the name '%s'" % name)


def sharing(obj):
    return [o.name for o in bpy.data.objects if o.data == obj.data and o != obj]


def wires(me):
    return read(me.edges, "vertices", 2)[read(me.edges, "is_loose", kind=bool)]


def joined(arrays):
    """The arrays of several objects as those of one: the numbers of points go on from object to object."""
    points = np.cumsum([0] + [len(own["co"]) for own in arrays])
    corners = np.cumsum([0] + [len(own.get("corners", ())) for own in arrays])
    first = {"corners": points, "ends": corners, "fixed": points, "seams": points, "tri": points}
    return {name: np.concatenate([own[name] + (first[name][i] if name in first else 0)
                                  for i, own in enumerate(arrays)]) for name in arrays[0]}


def triangles_of(obj):
    obj.data.calc_loop_triangles()
    triangles = read(obj.data.loop_triangles, "vertices", 3).ravel()
    triangles = wound(triangles, np.arange(3, len(triangles) + 1, 3), obj)
    return {"co": world(obj), "tri": triangles.reshape(-1, 3)}


NOTHING = {"co": np.empty((0, 3)), "corners": np.empty(0, int), "ends": np.empty(0, int), "fixed": np.empty(0, int),
           "seams": np.empty((0, 2), int)}


def read_objects(request, folder):
    arrays, reply = {}, {"source_modifiers": [], "origin": [0.0, 0.0, 0.0]}
    if request["source"] is not None:
        # It may be in another file, which has to be left before the mesh is read.
        open_file(request["source_blend"])
        found = named_objects(request["source"])
        own = [triangles_of(obj) for obj in found]
        source = joined(own)
        ends = np.cumsum([len(part["tri"]) for part in own])
        arrays.update(src_co=source["co"], src_tri=source["tri"], src_ends=ends)
        reply["source_modifiers"] = [m.name for obj in found for m in obj.modifiers]
        reply["origin"] = place(found[0])[:3, 3].tolist()
    if request["blend"] is None:
        np.savez(os.path.join(folder, "mesh.npz"), **arrays)
        return {"parts": [], **reply}
    open_file(request["blend"])
    if request["new"] is not None:
        new_object(request["new"], request["blend"])
        np.savez(os.path.join(folder, "mesh.npz"), **NOTHING, **arrays)
        return {"parts": [], **reply}
    parts, own = [], []
    for obj in own_objects(request["object"]):
        me = obj.data
        pin = obj.vertex_groups.get("pin")
        fixed = [v.index for v in me.vertices if any(g.group == pin.index for g in v.groups)] if pin else []
        ends = np.cumsum(read(me.polygons, "loop_total"))
        own.append({"co": world(obj), "corners": wound(read(me.loops, "vertex_index"), ends, obj), "ends": ends,
                    "fixed": np.array(fixed, int), "seams": seams_of(me).reshape(-1, 2)})
        parts.append({"object": obj.name, "points": len(me.vertices), "faces": len(me.polygons),
                      "prints": prints_of(obj), "mirror": mirror_of(obj),
                      "modifiers": [m.name for m in obj.modifiers],
                      "materials": [slot.material.name if slot.material else "" for slot in obj.material_slots],
                      "face_material": read(me.polygons, "material_index").tolist(), "wires": len(wires(me)),
                      "groups": len(obj.vertex_groups),
                      "keys": len(me.shape_keys.key_blocks) if me.shape_keys else 0})
    reply["origin"] = place(bpy.data.objects[parts[0]["object"]])[:3, 3].tolist()
    arrays.update(joined(own))
    np.savez(os.path.join(folder, "mesh.npz"), **arrays)
    return {"parts": parts, **reply}


def local(obj, co):
    inverse = np.linalg.inv(place(obj))
    return co @ inverse[:3, :3].T + inverse[:3, 3]


def paint(me, colors):
    """Color the faces, or take the colors of a save before away where there are none."""
    if colors is None:
        if COLORS in me.color_attributes:
            me.color_attributes.remove(me.color_attributes[COLORS])
        return
    if COLORS not in me.color_attributes:
        me.color_attributes.new(COLORS, "BYTE_COLOR", "CORNER")
    colors = np.column_stack([colors / 255, np.ones(len(me.polygons))])
    corners = np.repeat(colors, read(me.polygons, "loop_total"), axis=0)
    me.color_attributes[COLORS].data.foreach_set("color_srgb", corners.ravel())
    me.color_attributes.active_color = me.color_attributes[COLORS]


def write_objects(request, folder):
    data = np.load(os.path.join(folder, "mesh.npz"))
    found = same_objects(request, "form")
    point, face, moved = 0, 0, 0
    for obj, part in zip(found, request["parts"]):
        colors = data["colors"][face:face + part["faces"]] if "colors" in data else None
        moved += write_object(obj, data["co"][point:point + part["points"]], colors, request["way"])
        point, face = point + part["points"], face + part["faces"]
    save_file(request["out"])
    return {"moved": moved, "sharing": [name for obj in found for name in sharing(obj)]}


def write_object(obj, there, colors, way):
    """Move the points of the object. `way` is what became of a way in the world when the whole was set elsewhere."""
    me = obj.data
    old = read(me.vertices, "co", 3, float)
    # Only what moved is written: the way to the world and back does not end at the very same numbers.
    moved = (there != world(obj)).any(1)
    co = np.where(moved[:, None], local(obj, there), old)
    axes = place(obj)[:3, :3]
    turn = np.linalg.inv(axes) @ np.array(way) @ axes if way else np.eye(3)
    normals = me.attributes.get("custom_normal")
    if way and normals and normals.data_type == "FLOAT_VECTOR":
        # Others are kept against the faces and go along by themselves.
        looks = read(normals.data, "vector", 3, float) @ np.linalg.inv(turn)
        long = np.linalg.norm(looks, axis=1, keepdims=True)
        normals.data.foreach_set("vector", np.divide(looks, long, out=looks, where=long > 0).ravel())
    if me.shape_keys:
        for key in me.shape_keys.key_blocks:
            key.data.foreach_set("co", (co + (read(key.data, "co", 3, float) - old) @ turn.T).ravel())
    me.vertices.foreach_set("co", co.ravel())
    paint(me, colors)
    me.update()
    return int(moved.sum())


def replace_objects(request, folder):
    data = dict(np.load(os.path.join(folder, "mesh.npz")))
    found = same_objects(request, "form", "seams")
    others = [name for obj in found for name in sharing(obj)]
    point, face, count, left, bare = 0, 0, [0, 0], [], 0
    for obj, part in zip(found, request["parts"]):
        own = own_part(data, point, point + part["points"], face, face + part["faces"])
        behind, without = replace_object(obj, own, part["modifier"])
        left, bare = left + behind, bare + without
        count = [count[0] + len(own["co"]), count[1] + len(own["ends"])]
        point, face = point + part["points"], face + part["faces"]
    save_file(request["out"])
    return {"points": count[0], "faces": count[1], "left": left, "bare": bare, "sharing": others}


def add_object(request, folder):
    """Put the mesh into the file as an object of its own, which has nothing from any other."""
    data = np.load(os.path.join(folder, "mesh.npz"))
    open_file(request["blend"])
    new_object(request["new"], request["blend"])
    origin = np.array(request["origin"])
    me = bpy.data.meshes.new(request["new"])
    build(me, data["co"] - origin, np.empty((0, 2), int), data["corners"], data["ends"], data["seams"])
    if "colors" in data:
        paint(me, data["colors"])
    obj = bpy.data.objects.new(request["new"], me)
    obj.location = origin
    bpy.context.scene.collection.objects.link(obj)
    save_file(request["out"])
    return {"points": len(data["co"]), "faces": len(data["ends"])}


def own_part(data, point, last_point, face, last_face):
    """What one object has of the whole: the faces that belong to it and their points, and those of its points that no
    face has. What belongs to none of the objects is with the first."""
    mine = (data["belongs"] >= face) & (data["belongs"] < last_face) | (data["belongs"] < 0) & (face == 0)
    starts = np.concatenate([[0], data["ends"][:-1]])
    sizes = data["ends"] - starts
    corners = data["corners"][np.repeat(mine, sizes)]
    known = (data["points_from"] >= point) & (data["points_from"] < last_point)
    from_here = known.copy()
    from_here[data["corners"]] = False
    from_here[corners] = True
    number = np.cumsum(from_here) - 1
    seams = data["seams"][from_here[data["seams"]].all(1)]
    out = {"co": data["co"][from_here], "corners": number[corners], "ends": np.cumsum(sizes[mine]),
           # To this object a point of another one is new.
           "points_from": np.where(known, data["points_from"] - point, -1)[from_here],
           "images": data["images"][from_here] * known[from_here], "seams": number[seams]}
    for name in ("faces_from", "belongs"):
        out[name] = np.where(data[name] < 0, -1, data[name] - face)[mine]
    return {**out, "colors": data["colors"][mine]} if "colors" in data else out


def build(me, co, lines, corners, ends, seams):
    """Give an empty mesh its points, edges without a face, faces and seams."""
    me.vertices.add(len(co))
    me.vertices.foreach_set("co", co.ravel())
    me.edges.add(len(lines))
    me.edges.foreach_set("vertices", lines.ravel())
    me.loops.add(len(corners))
    me.loops.foreach_set("vertex_index", corners)
    me.polygons.add(len(ends))
    me.polygons.foreach_set("loop_start", ends - np.diff(ends, prepend=0))
    me.update(calc_edges=True)
    seams = {(min(a, b), max(a, b)) for a, b in seams.tolist()}
    marked = [(min(a, b), max(a, b)) in seams for a, b in read(me.edges, "vertices", 2).tolist()]
    me.edges.foreach_set("use_seam", marked)


def replace_object(obj, data, modifier):
    """Give the object a new mesh: a copy of the old one with other points and faces. Returns what stays behind, and how
    many faces have no UV."""
    old, name, groups = obj.data, obj.data.name, len(obj.vertex_groups)
    faces_from, points_from, images = data["faces_from"], data["points_from"], data["images"] > 0
    # As in write_object, what did not move keeps its numbers.
    same = (points_from >= 0) & ~images & (data["co"] == world(obj)[points_from]).all(1)
    co = np.where(same[:, None], read(old.vertices, "co", 3, float)[points_from], local(obj, data["co"]))
    lines, cut = carry_wires(old, points_from, images)
    ends = data["ends"]
    corners = wound(data["corners"], ends, obj)

    # A copy has all that does not go by points and faces, such as materials and custom properties.
    me = obj.data = old.copy()
    if me.shape_keys:
        obj.shape_key_clear()
    me.clear_geometry()
    build(me, co, lines, corners, ends, data["seams"])
    # A face that belongs to none of the old ones has the first material and is smooth.
    for what, kind, other in (("material_index", int, 0), ("use_smooth", bool, True)):
        worn = read(old.polygons, what, kind=kind)[data["belongs"]]
        me.polygons.foreach_set(what, np.where(data["belongs"] < 0, other, worn))
    owner = np.repeat(np.arange(len(ends)), np.diff(ends, prepend=0))
    images = np.isin(owner, owner[images[corners]])
    mirror = obj.modifiers[modifier] if modifier else None
    bare = carry_uv(old, me, points_from[corners], faces_from, owner, images, mirror)
    known = {"position", "material_index", "sharp_face", "uv_seam", COLORS} | {layer.name for layer in old.uv_layers}
    left = [a.name for a in old.attributes if a.name not in known and not a.is_internal and a.name[0] != "."]
    if cut:
        left.append("%d edges without a face" % cut)
    if old.shape_keys:
        left.append("%d shape keys" % len(old.shape_keys.key_blocks))
    if groups:
        left.append("%d vertex groups" % groups)
    if "colors" in data:
        paint(me, data["colors"])

    old.name = name + "_before"
    me.name = name
    if mirror:
        obj.modifiers.remove(mirror)
    return left, bare


def carry_wires(old, points_from, images):
    """The edges without a face between the points there are now, and how many have lost a point."""
    found, new = wires(old), np.arange(len(points_from))
    sides, gone = [], 0
    if len(found):
        now = np.full(len(old.vertices), -1)
        now[points_from[(points_from >= 0) & ~images]] = new[(points_from >= 0) & ~images]
        both = now.copy()
        both[points_from[images]] = new[images]
        sides = [now[found], both[found]]
        gone = int((sides[0] < 0).any(1).sum())
    lines = np.sort(np.concatenate(sides or [found]), axis=1)
    return np.unique(lines[(lines >= 0).all(1)], axis=0), gone


def carry_uv(old, me, points, faces_from, owner, images, mirror):
    """Copy the UV maps for each face that has only corners of the old one it is made of, those of `images` as the
    modifier does it. Returns how many faces are left without; all their corners are at one place."""
    if not old.uv_layers:
        return 0
    count, faces = len(old.vertices), faces_from[owner]
    known = np.repeat(np.arange(len(old.polygons)), read(old.polygons, "loop_total")) * count
    known += read(old.loops, "vertex_index")
    order, wanted = np.argsort(known), faces * count + points
    at = order[np.searchsorted(known, wanted, sorter=order).clip(max=len(known) - 1)]
    bare = np.zeros(len(faces_from), bool)
    bare[owner[(points < 0) | (faces < 0) | (known[at] != wanted)]] = True
    for layer in old.uv_layers:
        new = me.uv_layers.new(name=layer.name, do_init=False)
        uv = read(layer.data, "uv", 2, float)[at]
        if mirror:
            for k, axis in enumerate("uv"):
                if getattr(mirror, "use_mirror_" + axis):
                    uv[images, k] = 1 - uv[images, k] + getattr(mirror, "mirror_offset_" + axis)
                uv[images, k] += getattr(mirror, "offset_" + axis)
        uv[bare[owner]] = 0
        new.data.foreach_set("uv", uv.ravel())
        new.active_render = layer.active_render
    me.uv_layers.active_index = old.uv_layers.active_index
    return int(bare.sum())


def main(folder):
    with open(os.path.join(folder, "request.json"), encoding="utf-8") as handle:
        request = json.load(handle)
    try:
        ways = {"open": read_objects, "save": write_objects, "replace": replace_objects, "add": add_object}
        reply = ways[request["do"]](request, folder)
    except Refused as refusal:
        reply = {"refused": str(refusal)}
    with open(os.path.join(folder, "reply.json"), "w", encoding="utf-8") as handle:
        json.dump(reply, handle)


main(sys.argv[-1])
