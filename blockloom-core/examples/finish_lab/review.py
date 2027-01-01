"""Run on a private X11 display at least 1920x1440. Each player exits before the next."""
import argparse
import json
import os
from pathlib import Path
import subprocess as sp
import time

import numpy as np
from PIL import Image, ImageGrab

parser = argparse.ArgumentParser()
parser.add_argument("player", type=Path)
parser.add_argument("gallery", type=Path)
parser.add_argument("out", type=Path)
parser.add_argument("--sequence", action="store_true")
parser.add_argument("--stress", action="store_true")
parser.add_argument("--profile", action="store_true")
parser.add_argument("--memory", action="store_true")
parser.add_argument("--poses", default="0,3,6,9,11")
args = parser.parse_args()
out = args.out.resolve()
out.mkdir(exist_ok=True, parents=True)

def play(name, pack, size=960, plain=False, profile=False, keys=()):
    env=dict(os.environ)
    for key in ("COMPARE_COSINE","PLAIN_MATERIALS","PROFILE_MEMORY","PROFILE_SECONDS","TRACE_FINISH"):
        env.pop("BLOCKLOOM_"+key,None)
    if name.startswith("cosine"):
        env["BLOCKLOOM_COMPARE_COSINE"]="1"
    if plain:
        env["BLOCKLOOM_PLAIN_MATERIALS"]="1"
    if profile:
        if args.memory:
            env["BLOCKLOOM_PROFILE_MEMORY"]="1"
        env.update(BLOCKLOOM_PROFILE_WARMUP="4" if args.memory else "7",
                   BLOCKLOOM_PROFILE_SECONDS="5" if args.memory else "12",
                   BLOCKLOOM_PROFILE_OUT=str(out/(name+".json")))
    else:
        env["BLOCKLOOM_TRACE_FINISH"]="1"
        env["RUST_LOG"]="info,blockloom_runtime::luminance=debug"
    log=out/(name+".log")
    print(name,flush=True)
    with log.open("wb") as f:
        proc=sp.Popen([args.player.resolve(),"--play",args.gallery.resolve()/(pack+".pack")],
                      stdout=f,stderr=f,env=env)
        try:
            if profile:
                assert proc.wait(timeout=65)==0
                summary=json.loads((out/(name+".json")).read_text())
                if args.memory:
                    assert summary["gpu_peak_bytes"]["samples"]>0
                else:
                    assert summary["gpu_samples"]>0
                return
            end=time.monotonic()+25
            while time.monotonic()<end:
                assert proc.poll() is None,log
                wins=sp.run(["xdotool","search","--onlyvisible","--pid",str(proc.pid)],
                            capture_output=True).stdout.split()
                if wins:
                    break
                time.sleep(.12)
            win=wins[0]
            height=size*3//4
            sp.check_call(["xdotool","windowsize",win,str(size),str(height)])
            sp.check_call(["xdotool","windowfocus",win])
            end=time.monotonic()+35
            while time.monotonic()<end:
                text=log.read_text()
                if text.count("Meter readback")>=32:
                    break
                assert proc.poll() is None,log
                time.sleep(.15)
            assert text.count("Meter readback")>=32,log
            time.sleep(.65)
            for k in ("",*keys):
                if k:
                    sp.check_call(["xdotool","keydown",k])
                    time.sleep(.1)
                    sp.check_call(["xdotool","keyup",k])
                    time.sleep(.6)
                im=ImageGrab.grab((0,0,size,height),xdisplay=os.environ["DISPLAY"])
                assert np.asarray(im).std()>5,log
                im.save(out/(name+k+".png"))
                if k and not args.sequence:
                    im.convert("L").save(out/(name+k+"-gray.png"))
            text=log.read_text()
            assert "ERROR" not in text and "panicked" not in text,log
            if plain or name in ("ssr","automatic","missing","zero","alpha"):
                assert "Finish slot" not in text and "Finish pipeline" not in text,log
            if name in ("ssr","automatic"):
                assert "Using base PBR" in text,log
            if name.startswith(("lit-","cosine-","view-","reference-")):
                assert all(f'Finish slot "{slot}"' in text for slot in ("Silk","Nacre","Brush")),log
            return np.asarray(im,dtype=float)
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=12)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait()

def transparent_copy(source, target):
    import struct
    data=source.read_bytes()
    size=struct.unpack_from("<I",data,12)[0]
    doc=json.loads(data[20:20+size])
    for material in doc["materials"]:
        material["alphaMode"]="BLEND"
        material["pbrMetallicRoughness"]["baseColorFactor"][3]=0.65
    blob=json.dumps(doc).encode()
    blob+=b" "*(-len(blob)%4)
    header=struct.pack("<4sIIII",b"glTF",2,len(data)+len(blob)-size,len(blob),0x4e4f534a)
    target.write_bytes(header+blob+data[20+size:])

def stress():
    import shutil
    from copy import deepcopy
    source=args.gallery.resolve()
    args.gallery=out/"cases"
    shutil.copytree(source/"assets",args.gallery/"assets",dirs_exist_ok=True)
    baseline=json.loads((source/"lit-6.pack").read_text())
    measurements={}
    for case in ("direct","indirect","cover","grazing","distance","subpixel","alpha","dim","ssr","automatic","missing","rough","smooth"):
        pack=deepcopy(baseline)
        scene=pack["project"]["scenes"][0]
        world=scene["world"]
        actors={a["name"]:a["components"] for a in scene["actors"]}
        brush=actors["Brush"]
        if case=="indirect":
            world["lighting"]["illuminance"]=0
            for light in ("Sweep","Rim"):
                actors[light][-1]["light"]["intensity"]=0
        elif case=="cover":
            actors["Backdrop"][0]["placement"]["position"]=[0,1.1,.7]
            actors["Backdrop"][1]["visual"]["size"]=[1.65,2,.1]
        elif case=="grazing":
            brush[0]["placement"]["rotation"][1]=81
        elif case=="alpha":
            for name in ("Nacre","Brush","Silk"):
                model=actors[name][1]["visual"]
                path=Path(model["path"])
                model["path"]=str(path.with_name("glass-"+path.name))
                transparent_copy(source/path,args.gallery/model["path"])
        elif case in ("distance","subpixel"):
            actors["Dolly"][0]["placement"]["position"][2]=22
            if case=="subpixel":
                actors["Dolly"][0]["placement"]["position"][0]+=.01
        elif case=="dim":
            world["post"]["exposure_ev"]+=1
        elif case in ("automatic","ssr"):
            world["post"]["auto_exposure" if case=="automatic" else case]["enabled"]=True
        elif case=="missing":
            for name in ("Nacre","Brush","Silk"):
                actors[name][-1]["material"]["finishes"][0]["slot"]="Removed"
        elif case in ("rough","smooth"):
            brush[1]["visual"]=dict(shape="Sphere",radius=.75,color="#cccccc")
            m=brush[-1]["material"]
            m["finishes"][0]["slot"]=""
            m["roughness"]=.9 if case=="rough" else .12
        (args.gallery/(case+".pack")).write_text(json.dumps(pack))
        a=play(case,case,keys=("2","3","1") if case=="direct" else ())
        if case=="direct":
            a=np.asarray(Image.open(out/"direct.png"),float)
        b=play(case+"-plain",case,plain=True)
        delta=np.abs(a-b)
        measurements[case]={"mae":float(delta.mean()),"middle_max":float(delta[288:432,408:552].max())}
        if case=="distance":
            far=(a,b)
        if case=="subpixel":
            measurements[case].update(lit_motion=float(np.abs(a-far[0]).mean()),
                                      plain_motion=float(np.abs(b-far[1]).mean()),
                                      difference_motion=float(np.abs(a-far[0]-b+far[1]).mean()))
        if case in ("ssr","automatic"):
            # Temporal effects vary even between two uncoated launches.
            again=play(case+"-repeat",case,plain=True)
            noise=np.abs(again-b)
            measurements[case].update(plain_repeat_mae=float(noise.mean()),
                                      plain_repeat_middle_max=float(noise[288:432,408:552].max()))
        (out/"checks.json").write_text(json.dumps(measurements,indent=2))
    for case in ("indirect","cover","missing","alpha"):
        assert measurements[case]["middle_max"]<=1,(case,measurements[case])
    assert measurements["direct"]["middle_max"]>1

def sequence():
    """Advance all three transforms from the same key event in one continuous player."""
    import shutil
    from uuid import uuid4
    source=args.gallery.resolve()
    args.gallery=out/"sequence"
    shutil.copytree(source/"assets",args.gallery/"assets",dirs_exist_ok=True)
    keys="qwertyuiopkl"
    modes=("lit","view","cosine","pbr","plain","reference")

    def step(kind):
        return dict(id=uuid4().hex,kind=kind)

    def number(v):
        return dict(kind="Number",value=v)

    def actors(pack):
        return {a["name"]:a for a in pack["project"]["scenes"][0]["actors"]}

    for mode in ("lit","view","pbr"):
        pack=json.loads((source/f"{mode}-0.pack").read_text())
        scene=actors(pack)
        for i,key in enumerate(keys):
            pose=actors(json.loads((source/f"{mode}-{i}.pack").read_text()))
            for name in ("Dolly","Sweep","Silk"):
                p=pose[name]["components"][0]["placement"]
                if name=="Silk":
                    action=dict(type="SetRotation",axis="Y",degrees=number(p["rotation"][1]))
                else:
                    x,y,z=map(number,p["position"])
                    action=dict(type="GoTo",x=x,y=y,z=z)
                scene[name].setdefault("strands",[]).append(dict(id=uuid4().hex,x=440*i,y=280,
                    instructions=[step(dict(type="WhenKeyPressed",key=key)),step(action)]))
        (args.gallery/(mode+".pack")).write_text(json.dumps(pack))
    for mode in modes:
        play(mode+"-s",mode if mode in ("view","pbr") else "lit",
             1920 if mode=="reference" else 960,plain=mode=="plain",keys=keys)

    previous=None
    rows=[]
    for i,key in enumerate(keys):
        frames={}
        for mode in modes:
            image=Image.open(out/f"{mode}-s{key}.png")
            raw=np.asarray(image,dtype=np.float32)
            frames[mode]=raw.reshape(720,2,960,2,3).mean((1,3)) if mode=="reference" else raw
        assert np.array_equal(frames["pbr"],frames["plain"]),key
        row=dict(pose=i,key=key)
        error=frames["lit"]-frames["reference"]
        if previous is not None:
            row["motion_error"]=float(np.abs(error-previous).mean())
        previous=error
        for mode in modes:
            row[mode]=float(np.abs(frames["lit"]-frames[mode]).mean())
        rows.append(row)
    (out/"sequence.json").write_text(json.dumps(rows,indent=2))

if args.sequence:
    sequence()
elif args.stress:
    stress()
elif args.profile or args.memory:
    for name in ("pbr","view","lit","cosine","plain"):
        play(name,"lit" if name in ("plain","cosine") else name,plain=name=="plain",profile=True)
else:
    metrics=[]
    last={}
    for i in args.poses.split(","):
        images={}
        for mode in ("lit","view","pbr","cosine","reference"):
            name=f"{mode}-{i}"
            ref=mode=="reference"
            im=play(name,f"{'lit' if ref or mode=='cosine' else mode}-{i}",1920 if ref else 960)
            images[mode]=im.reshape(720,2,960,2,3).mean((1,3)) if ref else im
        if not metrics:
            for m in ("zero","plain"):
                cmp=play(m,f"{'lit' if m=='plain' else m}-{i}",plain=m=="plain",keys=("a","d","2","3","1") if m=="plain" else ())
                if m=="plain":
                    cmp=np.asarray(Image.open(out/"plain.png"),float)
                print(m,"vs PBR MAE",np.abs(cmp-images["pbr"]).mean(),flush=True)
                assert np.array_equal(cmp,images["pbr"]),m
        errors={k:np.abs(images["lit"]-v) for k,v in images.items()}
        row=dict(pose=i,display_mae={k:float(v.mean()) for k,v in errors.items()})
        if last:
            row["delta_mae"]=float(np.abs((images["lit"]-last["lit"])-(images["reference"]-last["reference"])).mean())
        last=images
        metrics.append(row)
        (out/"comparison.json").write_text(json.dumps(metrics,indent=2))
