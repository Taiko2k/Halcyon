# Made by Halcyon for a simple gizmo. What it does is in gizmo.py, as run(inputs, out).
"""Speaks Halcyon's scaffold protocol for gizmo.py. Each run is a process of its own, so that it can be stopped
and may print whatever it likes."""

import json
import os
import queue
import shutil
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
MOST_DETAIL = 4000

lock = threading.Lock()


def say(kind, **more):
    with lock:
        try:
            print(json.dumps({"type": kind, **more}), flush=True)
        except (BrokenPipeError, ValueError):
            pass


def free_path(folder, name):
    stem, extension = os.path.splitext(name)
    path, count = os.path.join(folder, name), 2
    while os.path.lexists(path):
        path, count = os.path.join(folder, f"{stem} {count}{extension}"), count + 1
    return path


def run_once():
    """The child: does one run, and says in a file what came of it."""
    task = json.load(sys.stdin)
    sys.path.insert(0, HERE)
    os.chdir(task["out"])
    import gizmo
    made = gizmo.run(task["inputs"], task["out"])
    if made is None:
        made = [os.path.join(task["out"], n) for n in sorted(os.listdir(task["out"]))]
    elif not isinstance(made, (list, tuple)):
        made = [made]
    files = []
    for one in made:
        one = os.fspath(one) if isinstance(one, os.PathLike) else str(one)
        path = os.path.abspath(one) if len(one) < 4000 and "\n" not in one and "\0" not in one else ""
        if path and os.path.isfile(path):
            # Results have to be in the folder for them; a file of the user's is never handed over itself.
            if os.path.commonpath([os.path.realpath(path), os.path.realpath(task["out"])]) != os.path.realpath(task["out"]):
                path = shutil.copyfile(path, free_path(task["out"], os.path.basename(path)))
        else:
            path = free_path(task["out"], "result.txt")
            with open(path, "w", encoding="utf-8") as f:
                f.write(one)
        files.append(path)
    with open(task["report"], "w", encoding="utf-8") as f:
        json.dump(files, f)


class Jobs:
    def __init__(self):
        self.lock = threading.Lock()
        self.waiting = queue.Queue()
        self.open = set()
        self.now = None
        threading.Thread(target=self.work, daemon=True).start()

    def add(self, job, thing, inputs, out):
        with self.lock:
            self.open.add(job)
        self.waiting.put((job, thing, inputs, out))

    def cancel(self, job):
        with self.lock:
            if job not in self.open:
                return
            self.open.discard(job)
            if self.now and self.now[0] == job:
                self.now[1].kill()
        say("error", job=job, text="Cancelled")

    def end(self, job, kind, **more):
        with self.lock:
            if job not in self.open:
                return
            self.open.discard(job)
        say(kind, job=job, **more)

    def work(self):
        while True:
            job, thing, inputs, out = self.waiting.get()
            try:
                self.one(job, thing, inputs, out)
            except Exception as error:  # One bad run must not end the program.
                self.end(job, "error", object=thing, text="It didn't work.", detail=f"{type(error).__name__}: {error}")

    def one(self, job, thing, inputs, out):
        report = out.rstrip("/") + ".report"
        with self.lock:
            if job not in self.open:
                return
            child = subprocess.Popen([sys.executable, "-B", os.path.join(HERE, "main.py"), "run"], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
            self.now = (job, child)
        say("progress", job=job, object=thing, fraction=None, text="Working")
        try:
            said, _ = child.communicate(json.dumps({"inputs": inputs, "out": out, "report": report}))
            with self.lock:
                self.now = None
            if child.returncode == 0 and os.path.exists(report):
                with open(report, encoding="utf-8") as f:
                    files = json.load(f)
                self.end(job, "result", object=thing, files=files, text="" if files else "It made nothing.")
            else:
                lines = said.strip().splitlines()
                last = lines[-1][:200] if lines else f"It ended with {child.returncode}."
                self.end(job, "error", object=thing, text=last, detail="gizmo.py said:\n" + said[-MOST_DETAIL:])
        finally:
            if os.path.exists(report):
                os.unlink(report)


def main():
    with open(os.path.join(HERE, "inputs.json"), encoding="utf-8") as f:
        design = json.load(f)
    kinds = {i["id"]: i for i in design}
    start = {i["id"]: i["choices"][0] for i in design if i.get("choices")}
    texts = [i["id"] for i in design if i["type"] == "text"]
    things = {}
    jobs = Jobs()

    def options(thing):
        for i in design:
            if i.get("choices"):
                yield {"id": i["id"], "label": i["label"], "choices": [{"id": c, "label": c} for c in i["choices"]],
                       "chosen": things[thing].get(i["id"])}

    for line in sys.stdin:
        try:
            m = json.loads(line)
            kind, thing = m.get("type"), m.get("object")
        except (ValueError, AttributeError):
            continue
        if kind == "start":
            say("ready")
        elif kind == "stop":
            break
        elif kind == "cancel":
            jobs.cancel(m.get("job"))
        elif kind == "gizmo" and m["state"] == "taken":
            things[thing] = dict(start)
            say("needs", object=thing)
            say("options", object=thing, options=list(options(thing)))
        elif kind == "gizmo":
            things.pop(thing, None)
        elif thing not in things:
            continue
        elif kind == "choose" and m["choice"] in (kinds.get(m["option"], {}).get("choices") or []):
            things[thing][m["option"]] = m["choice"]
            say("options", object=thing, options=list(options(thing)))
        elif kind == "input" and m["input"] in kinds:
            of = kinds[m["input"]]
            value = m.get("text") if "text" in m else m.get("files")
            if of["type"] in ("file", "folder") and value:
                value = value[0]
            if value:
                things[thing][m["input"]] = value
            else:
                things[thing].pop(m["input"], None)
        elif kind in ("run", "spoken"):
            if kind == "spoken" and len(texts) == 1:
                things[thing][texts[0]] = m["text"]
                say("set", object=thing, input=texts[0], text=m["text"])
            missing = [i for i in design if i["id"] not in things[thing] and not i.get("optional")]
            if missing:
                say("error", job=m["job"], object=thing, text="First set " + ", ".join(i["label"] for i in missing) + ".",
                    inputs=[i["id"] for i in missing])
            else:
                all_of_them = {i["id"]: things[thing].get(i["id"]) for i in design}
                jobs.add(m["job"], thing, all_of_them, m["temp"])


if __name__ == "__main__":
    if sys.argv[1:] == ["run"]:
        run_once()
    else:
        main()
