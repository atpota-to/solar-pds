#!/usr/bin/env python3
"""many.py OUT ROUNDS SEED NAME... [-- arguments for round.py] : every server once in each round,
each time in another order. One line of JSON for each goes to OUT. Alone on the machine."""
import json, os, random, subprocess, sys, time
B = os.path.dirname(os.path.abspath(__file__)); args = sys.argv[1:]; rest = []
if "--" in args: rest = args[args.index("--") + 1:]; args = args[:args.index("--")]
out, rounds, seed, names = args[0], int(args[1]), int(args[2]), args[3:]; draw = random.Random(seed)
for n in range(rounds):
    order = names[:]; draw.shuffle(order)
    for place, name in enumerate(order):
        real = name.split("=")[0]; t = time.time()
        r = subprocess.run([B + "/netns.sh", "python3", B + "/round.py", real, *rest], capture_output=True, text=True)
        try: d = json.loads(r.stdout.splitlines()[-1])
        except Exception: d = {"name": real, "ops": {}, "failed": (r.stderr or r.stdout)[-1500:]}
        d |= {"as": name, "round": n, "place": place, "load1": os.getloadavg()[0]}
        with open(out, "a") as f: f.write(json.dumps(d) + "\n")
        print(time.strftime("%H:%M:%S"), n, name, "FAILED" if "failed" in d else "ok", round(time.time() - t), flush=True)
