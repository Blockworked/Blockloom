"""Turned ceramic, brushed dial and folding wing. Write self-contained binary glTF."""
import json
import random
import struct
import sys
from math import sin, cos, pi, sqrt, hypot
from pathlib import Path

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
gold = ("Gilt", [.91,.53,.19], .85, .25)
ink = ("Enamel", [.018,.031,.055], .45, .32)
ivory = ("Ivory", [.95,.84,.64], .1, .25)
parts = {}

def grid(material, cols, rows, point, normal=None):
    vertices, normals, indices = parts.setdefault(material[0], ([],[],[]))
    for j in range(rows+1):
        for i in range(cols+1):
            u,v=i/cols,j/rows
            x,y,z=point(u,v)
            a,b,c=normal(u,v) if normal else (0,0,1)
            n=hypot(a,b,c)
            vertices.extend([-x,y,-z])
            normals.extend([-a/n,b/n,-c/n])
            k=len(vertices)//3-1
            if i and j:
                indices.extend([k-cols-2,k-cols-1,k,k-cols-2,k,k-1])

def save(name,*mats):
    data=bytearray()
    doc=dict(asset={"version":"2.0"},scene=0,scenes=[dict(nodes=[0])],nodes=[dict(mesh=0)],
             meshes=[dict(primitives=[])],materials=[],accessors=[],bufferViews=[])
    def accessor(values,idx=False):
        a=dict(bufferView=len(doc["bufferViews"]),componentType=5125 if idx else 5126,
               count=len(values) if idx else len(values)//3,type="SCALAR" if idx else "VEC3")
        if not idx:
            for key,fn in (("min",min),("max",max)):
                a[key]=[fn(values[i::3]) for i in range(3)]
        doc["accessors"].append(a)
        doc["bufferViews"].append(dict(buffer=0,byteOffset=len(data),byteLength=4*len(values)))
        data.extend(struct.pack("<%d%s"%(len(values),"I" if idx else "f"),*values))
        return len(doc["accessors"])-1
    for i,(slot,color,metal,rough) in enumerate(mats):
        doc["materials"].append(dict(name=slot,doubleSided=True,pbrMetallicRoughness=dict(
            baseColorFactor=color+[1],roughnessFactor=rough,metallicFactor=metal)))
        vs,ns,ix=parts[slot]
        doc["meshes"][0]["primitives"].append(dict(material=i,
            attributes=dict(POSITION=accessor(vs),NORMAL=accessor(ns)),indices=accessor(ix,True)))
    doc["buffers"]=[dict(byteLength=len(data))]
    text=json.dumps(doc,separators=(",",":")).encode()
    text+=b" "*(-len(text)%4)
    (out/(name+".glb")).write_bytes(struct.pack("<4sIIII",b"glTF",2,28+len(text)+len(data),len(text),0x4e4f534a)
        +text+struct.pack("<II",len(data),0x004e4942)+data)
    parts.clear()

def beacon():
    """A stable center slot with visible source revisions in the base rail."""
    slots = [(name, [.88,.83,.69], .13, .23) for name in ("Port", "Opal", "Starboard")]
    for j, material in enumerate(slots):
        x = (j-1)*1.54
        grid(material, 32, 20,
             lambda u,v: (x+.67*sin((u-.5)*pi), 1.9*v-.95, .47*cos((u-.5)*pi)),
             lambda u,v: (sin((u-.5)*pi), 0, cos((u-.5)*pi)))
        grid(material, 1, 1, lambda u,v: (x+u*1.25-.625, v*.09+1.1+j*.14, .1))
    grid(gold, 1, 1, lambda u,v: (u*4.6-2.3, v*.12-1.07, .3))
    save("initial", *slots, gold)
    data = (out/"initial.glb").read_bytes()
    size = struct.unpack_from("<I", data, 12)[0]
    order = [1, 3, 0, 2]
    rails = {"reorder":[.01,.95,.15,1], "duplicate":[.95,.09,.01,1],
             "missing":[.01,.11,.96,1], "removed":[.98,.18,.84,1]}
    for name, color in rails.items():
        doc = json.loads(data[20:20+size])
        doc["materials"] = [doc["materials"][i] for i in order]
        for prim in doc["meshes"][0]["primitives"]:
            prim["material"] = order.index(prim["material"])
        if name == "missing":
            doc["materials"][0]["name"] = "Ivory"
        if name == "duplicate":
            doc["materials"][2]["name"] = "Opal"
        doc["materials"][1]["pbrMetallicRoughness"]["baseColorFactor"] = color
        if name == "removed":
            # Merge the center into Port. Gilt takes the old index.
            doc["materials"].pop(0)
            for prim in doc["meshes"][0]["primitives"]:
                index = prim["material"]
                prim["material"] = index-1 if index else 1
        blob = json.dumps(doc).encode()
        blob += b" "*(-len(blob)%4)
        header = struct.pack("<4sIIII", b"glTF", 2, len(data)+len(blob)-size, len(blob), 0x4e4f534a)
        (out/(name+".glb")).write_bytes(header+blob+data[20+size:])


if sys.argv[2:] == ["--beacon"]:
    beacon()
    sys.exit(0)


def ring(m,r,R,z):
    grid(m,128,1,lambda u,v:((R-v*(R-r))*cos(2*pi*u),(R-v*(R-r))*sin(2*pi*u),z))

pearl=("Nacre",[.87,.86,.79],.22,.19)
profile=[(.02,-.78),(.39,-.78),(.39,-.73),(.34,-.69),(.44,-.65),(.58,-.51),
         (.66,-.32),(.68,-.12),(.64,.10),(.55,.27),(.38,.43),(.27,.56),(.27,.67),
         (.35,.77),(.35,.81),(.31,.81),(.23,.68),(.23,.5)]
for i,((r,y),(R,Y)) in enumerate(zip(profile,profile[1:])):
    m=gold if i in (1,13,14) else ink if i in (2,15,16) else pearl
    def n(u,v):
        def slope(k):
            p,q=profile[max(k-1,0)],profile[min(k+1,len(profile)-1)]
            return (q[0]-p[0])/max(.001,q[1]-p[1])
        return sin(2*pi*u),-((1-v)*slope(i)+v*slope(i+1)),cos(2*pi*u)
    def turned(u,v):
        radius=r+(R-r)*v
        if m==pearl:
            before=profile[i-1][0]
            after=profile[i+2][0]
            radius+=.5*v*(1-v)*((1-v)*(2*r-R-before)+v*(2*R-r-after))
        return radius*sin(2*pi*u),y+(Y-y)*v,radius*cos(2*pi*u)
    grid(m,144,6,turned,n)
for y,r,w in [(-.32,.662,.017),(-.27,.676,.006),(.10,.644,.012)]:
    grid(gold,144,1,lambda u,v:(r*sin(2*pi*u),y+w*v,r*cos(2*pi*u)),
         lambda u,v:(sin(2*pi*u),0,cos(2*pi*u)))
save("flask",pearl,gold,ink)

steel=("Brush",[.68,.73,.79],.78,.34)
ring(ink,0,.765,-.01)
ring(steel,0,.71,0)
ring(gold,.726,.742,.002)
rng=random.Random(529)
for _ in range(270):
    y=rng.uniform(-.68,.68)
    w=sqrt(.70**2-y*y)
    x=rng.uniform(-w,w)
    length=min(w-x,rng.uniform(.03,.49))
    grid(steel,1,1,lambda u,v:(x+length*u,y+v*.002,.002),
         lambda u,v:(.02,.45,1))
ring(ink,0,.142,.012)
ring(gold,0,.095,.022)
for m,w,h,z in [(ink,.084,.867,.006),(ivory,.044,.837,.009)]:
    grid(m,1,1,lambda u,v:((2*u-1)*w*(1-.95*v),.15+v*(h-.15),z))
save("dial",steel,ink,gold,ivory)

silk=("Silk",[.4,.72,.78],.45,.26)
def wing(u,v):
    t=2.3*v-1.06
    r=.05+u*(1.03+.24*sin(t*3)+.032*cos(t*27))
    return r*cos(t),r*sin(t)*.86,.19*sin(u*pi)*cos(t)+.014*cos(12*t)*u
for k in range(12):
    for m,a,b in [(ink,0,.024),(silk,.024,.97),(ink,.97,1)]:
        grid(m,18,6,lambda u,v:wing(.91*u,(k+a+(b-a)*v)/12),
             lambda u,v:(-.4*cos(u*pi),.12*cos(2*pi*v),1))
    grid(ink,3,6,lambda u,v:wing(.91+.09*u,(k+v)/12))
    grid(gold,1,3,lambda u,v:wing(.935+.025*u,(k+.38+.24*v)/12))
save("wing",silk,ink,gold)
