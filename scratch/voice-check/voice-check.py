"""Checks voice input on a Mac: keys, microphone, speed and memory.

  python3 voice-check.py prepare   downloads what is needed and builds the recorder
  python3 voice-check.py speed     speed and memory with computer voices, in Halter's sandbox
  python3 voice-check.py me        keys, microphone and your own voice, about 3 minutes

Everything stays in this folder. The numbers go to results.txt. Recordings of a person are deleted
as soon as they have been turned into text.
"""
import glob, hashlib, json, os, re, select, shutil, subprocess, sys, termios, time, tty

HERE = os.path.dirname(os.path.realpath(__file__))
MAC = sys.platform == "darwin"
RUN = os.path.join(HERE, "run")
SOCKET = os.path.join(RUN, "model.sock")
PROGRAMS = os.path.join(HERE, "llama.cpp")
MODELS = os.path.join(HERE, "models")
RECORDER = os.path.join(HERE, "recorder", "target", "release", "recorder")
RESULTS = os.path.join(HERE, "results.txt")
LLAMA = ("https://github.com/ggml-org/llama.cpp/releases/download/b13435/llama-b13435-bin-macos-arm64.tar.gz",
         "b8fc9481304339d3cc5f65765c15a586ac23685a889e7f1c0d72a2e3218240b4")
HUB = "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/"
FILES = {"Qwen3-ASR-1.7B-Q8_0.gguf": "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
         "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf": "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883"}
# Names a session could hold: the ones in the sentences below, among others.
NAMES = ("halter, main, gate_verdicts.rs, cargo test, halter-core, driver.rs, ratatui, crossterm, README.md, "
         "clippy, bubblewrap, seatbelt.rs, policy.toml, Cargo.lock, git push, kubectl, pnpm, tokio, serde, "
         "llama_model.rs, price_list.rs, state.rs, /settings, /model")
SENTENCES = ["Run cargo test for the halter-core crate and fix whatever fails in gate_verdicts.rs.",
             "Why does ratatui redraw the whole screen when crossterm sends a resize event?",
             "Move the socket code out of llama_model.rs, then run clippy and git push."]
LONG = ("The build failed on the second machine because the test for the reader waited on a file that was never "
        "written. I would like you to find out why, and to write down what you tried before you change anything. ")

# Halter's own profile for the program that runs a model, from crates/halter-core/src/sandbox/model_sandbox.rs.
PROFILE = r'''(version 1)
(deny default)
(deny process-info*)
(allow process-info* (target self))
(allow signal (target self))
(allow process-exec (literal (param "PROGRAM")))
(allow file-read*
  (literal "/")
  (subpath "/usr/lib")
  (subpath "/usr/share")
  (subpath "/System/Library")
  (subpath "/System/Volumes/Preboot/Cryptexes")
  (literal "/dev/null")
  (literal "/dev/random")
  (literal "/dev/urandom")
  (subpath (param "PROGRAM_FOLDER"))
  (subpath (param "FOLDER")))
(allow file-write* (subpath (param "FOLDER")))
(allow file-write-data (literal "/dev/null") (regex #"^/dev/fd/[0-9]+$"))
(allow network-bind (local unix-socket (subpath (param "FOLDER"))))
(allow network-inbound (local unix-socket (subpath (param "FOLDER"))))
(allow sysctl-read)
(deny sysctl-read (sysctl-name-prefix "kern.proc") (sysctl-name-prefix "net."))
(allow iokit-open
  (iokit-user-client-class "AGXDeviceUserClient")
  (iokit-user-client-class "AGXSharedUserClient")
  (iokit-user-client-class "IOSurfaceRootUserClient"))
(allow iokit-get-properties)
(deny iokit-get-properties
  (iokit-property "IOUserClientCreator")
  (iokit-property "IOPlatformSerialNumber")
  (iokit-property "IOPlatformUUID")
  (iokit-property "IOMACAddress")
  (iokit-property "USB Serial Number"))
(allow mach-lookup
  (global-name "com.apple.MTLCompilerService")
  (xpc-service-name "com.apple.MTLCompilerService"))
'''


def note(line):
    print(line, flush=True)
    with open(RESULTS, "a") as file:
        file.write(line + "\n")


def sha256(path):
    total = hashlib.sha256()
    with open(path, "rb") as file:
        for part in iter(lambda: file.read(1 << 22), b""):
            total.update(part)
    return total.hexdigest()


def download(url, path, checksum):
    if not os.path.exists(path):
        print("Downloading", os.path.basename(path), flush=True)
        subprocess.run(["curl", "-fL", "--retry", "3", "-C", "-", "-sS", "-o", path + ".part", url], check=True)
        if sha256(path + ".part") != checksum:
            os.remove(path + ".part")
            sys.exit(f"{os.path.basename(path)} has the wrong checksum and was deleted. Run this again.")
        os.rename(path + ".part", path)


def prepare():
    os.makedirs(MODELS, exist_ok=True)
    os.makedirs(PROGRAMS, exist_ok=True)
    if not os.path.exists(os.path.join(PROGRAMS, "llama-server")):
        archive = os.path.join(HERE, "llama.tar.gz")
        download(LLAMA[0], archive, LLAMA[1])
        subprocess.run(["tar", "-xzf", archive, "-C", PROGRAMS, "--strip-components", "1"], check=True)
        os.remove(archive)
    for name, checksum in FILES.items():
        download(HUB + name, os.path.join(MODELS, name), checksum)
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=os.path.join(HERE, "recorder"), check=True)
    print("Ready.")


def start():
    """Starts the speech model in the sandbox. Returns it, with the seconds until it was ready."""
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN)
    program = os.path.join(PROGRAMS, "llama-server")
    model, sound = (os.path.join(MODELS, name) for name in FILES)
    command = [program, "-m", model, "--mmproj", sound, "--host", SOCKET, "-c", "8192", "--parallel", "1",
               "--offline", "--no-ui", "--no-slots", "--cache-ram", "0"]
    if MAC:
        profile, given = PROFILE, {"PROGRAM": program, "PROGRAM_FOLDER": PROGRAMS, "FOLDER": RUN}
        for number, path in enumerate([model, sound]):
            profile += f'(allow file-read* (literal (param "MODEL_{number}")))\n'
            given[f"MODEL_{number}"] = path
        above, folder = [], HERE
        while folder != "/":
            above.append(folder)
            folder = os.path.dirname(folder)
        for number, path in enumerate(above):
            profile += f'(allow file-read-metadata (literal (param "ABOVE_{number}")))\n'
            given[f"ABOVE_{number}"] = path
        command = ["/usr/bin/sandbox-exec", "-p", profile] + [f"-D{k}={v}" for k, v in given.items()] + command
    begun = time.time()
    log = open(os.path.join(HERE, "server.log"), "w")
    server = subprocess.Popen(command, cwd=RUN, env={"HOME": RUN, "TMPDIR": RUN}, stdin=subprocess.DEVNULL,
                              stdout=log, stderr=log)
    while time.time() - begun < 90 and server.poll() is None:
        answer = subprocess.run(["curl", "-s", "--unix-socket", SOCKET, "http://m/health"], capture_output=True)
        if b"ok" in answer.stdout:
            return server, time.time() - begun
        time.sleep(0.05)
    stop(server)
    sys.exit("The speech model did not start. The end of server.log:\n" + open(log.name).read()[-1500:])


def stop(server):
    server.kill()
    server.wait()


def ask(path, names=None):
    command = ["curl", "-sS", "-m", "700", "--unix-socket", SOCKET, "http://m/v1/audio/transcriptions",
               "-F", "file=@" + path, "-F", "model=x"]
    if names:
        command += ["--form-string", "prompt=" + names]
    begun = time.time()
    answer = subprocess.run(command, capture_output=True, text=True)
    try:
        text = json.loads(answer.stdout).get("text", answer.stdout[:300])
    except ValueError:
        text = "NO ANSWER " + answer.stdout[:300] + answer.stderr[:300]
    return text.strip(), time.time() - begun


def seconds_of(path):
    """The length of a 16 kHz recording with 2 bytes a sample."""
    return os.path.getsize(path) / 32000


def footprint(server):
    answer = subprocess.run(["footprint", "-p", str(server.pid)], capture_output=True, text=True).stdout
    found = re.search(r"Footprint: *([\d.]+ \w+)", answer)
    size = subprocess.run(["ps", "-o", "rss=", "-p", str(server.pid)], capture_output=True, text=True).stdout
    return f"footprint {found.group(1) if found else 'unknown'}, resident {int(size or 0) / 1e6:.1f} GB"


def speed():
    note(f"\n== Speed, {time.strftime('%Y-%m-%d %H:%M')}, load {os.getloadavg()[0]:.1f}")
    clips = {}
    texts = {"sentence": SENTENCES[0], "minute": LONG * 5, "five minutes": LONG * 26}
    for name, text in texts.items():
        clips[name] = os.path.join(HERE, name.replace(" ", "-") + ".wav")
        if not os.path.exists(clips[name]):
            subprocess.run(["say", "-o", clips[name], "--data-format=LEI16@16000", text], check=True)
    for turn in ("first start", "second start"):
        server, ready = start()
        try:
            note(f"{turn}: ready after {ready:.1f} s")
            text, first = ask(clips["sentence"], NAMES)
            note(f"  first answer {first:.2f} s for {seconds_of(clips['sentence']):.1f} s of speech: {text}")
        finally:
            if turn == "first start":
                stop(server)
    try:
        times = sorted(ask(clips["sentence"], NAMES)[1] for _ in range(5))
        note(f"sentence, 5 more: fastest {times[0]:.2f}, middle {times[2]:.2f}, slowest {times[4]:.2f} s")
        note("memory after sentences: " + footprint(server))
        for name in ("minute", "five minutes"):
            text, took = ask(clips[name], NAMES)
            said, wanted = len(text.split()), len(texts[name].split())
            note(f"{name}: {took:.1f} s for {seconds_of(clips[name]):.0f} s of speech, {said} words of {wanted}, "
                 f"ends with: {text[-60:]}")
        note("memory after five minutes: " + footprint(server))
    finally:
        stop(server)
    log = open(os.path.join(HERE, "server.log")).read()
    note("graphics chip: " + ", ".join(sorted(set(re.findall(r"offloaded \d+/\d+ layers|using device \w+", log)))
                                         or ["not named in server.log"]))


def keys(question, until):
    """Shows the question and gives the bytes of each key event with its time in ms, until `until` says enough."""
    print(question, flush=True)
    events, begun, before = [], time.time(), termios.tcgetattr(0)
    tty.setraw(0)
    sys.stdout.write("\x1b[>3u")
    sys.stdout.flush()
    try:
        while time.time() - begun < 30 and not until(events):
            if select.select([0], [], [], 0.05)[0]:
                data = os.read(0, 1024)
                if b"\x03" in data or b"[99;5" in data:
                    raise KeyboardInterrupt
                events.append((round((time.time() - begun) * 1000), data))
    finally:
        sys.stdout.write("\x1b[<u")
        sys.stdout.flush()
        time.sleep(0.2)
        termios.tcsetattr(0, termios.TCSAFLUSH, before)
    return events


def quiet_for(seconds):
    begun = time.time()
    return lambda events: bool(events) and time.time() - begun - events[-1][0] / 1000 > seconds


def held_key():
    note("terminal: " + ", ".join(f"{name}={os.environ.get(name)}" for name in ("TERM_PROGRAM", "TERM", "TMUX") if os.environ.get(name)))
    for name in ("InitialKeyRepeat", "KeyRepeat"):
        value = subprocess.run(["defaults", "read", "-g", name], capture_output=True, text=True).stdout.strip()
        note(f"  setting {name}: {value or 'not changed'}")
    for number in (1, 2):
        events = keys(f"\n{number}. Hold the space bar for about 3 seconds, then let go.", quiet_for(1.2))
        gaps = [later[0] - earlier[0] for earlier, later in zip(events, events[1:])]
        note(f"  hold {number}: {len(events)} events, first gap {gaps[0] if gaps else '-'} ms, other gaps "
             f"{min(gaps[1:], default='-')} to {max(gaps[1:], default='-')} ms, first {events[:2]}, last {events[-1:]}")
    events = keys("\n3. Tap the space bar three times, then type the letter a.", quiet_for(1.2))
    note(f"  taps: {events}")


def record(path, longest, until_return):
    recorder = subprocess.Popen([RECORDER, path, str(longest)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True)
    if until_return:
        input("   Listening. Press return when you have finished. ")
        said, errors = recorder.communicate("\n")
    else:
        said = recorder.stdout.read()
        errors = recorder.stderr.read()
        recorder.wait()
    if recorder.returncode or not said:
        sys.exit("The microphone did not work: " + errors[-500:])
    return json.loads(said)


def me():
    note(f"\n== Keys, microphone and voice, {time.strftime('%Y-%m-%d %H:%M')}")
    held_key()
    print("\nGetting the speech model ready.", flush=True)
    server, _ = start()
    clip = os.path.join(HERE, "yours.wav")
    try:
        input("\n4. Next, 5 seconds of your quiet room. macOS may ask if your terminal can use the microphone:\n"
              "   choose Allow. Press return, then say nothing. ")
        room = record(clip, 5, False)
        if room["all_zero"]:
            input("   Only silence came in. If macOS asked, choose Allow. If not, open System Settings, Privacy & Security,\n"
                  "   Microphone, and turn your terminal on. Then press return to try again. ")
            room = record(clip, 5, False)
        note(f"  quiet room: {room}")
        if room["all_zero"]:
            sys.exit("Still only silence. The microphone may be muted, or the terminal needs to be opened again "
                     "after the change. Then run the same line again.")
        text, _ = ask(clip, NAMES)
        note(f"  words written for the quiet room: {text or 'none'}")
        for number, sentence in enumerate(SENTENCES, 5):
            input(f"\n{number}. Read this aloud, as you would say it to a person:\n\n   {sentence}\n\n   Press return to start. ")
            heard = record(clip, 60, True)
            with_names, took = ask(clip, NAMES)
            without, _ = ask(clip)
            note(f"  asked:         {sentence}\n  with names:    {with_names}\n  without names: {without}\n"
                 f"  {took:.2f} s, {heard}")
        input(f"\n{5 + len(SENTENCES)}. Say anything you like, in your own words, about code. Nothing you say here is kept.\n"
              "   Press return to start. ")
        heard = record(clip, 60, True)
        text, took = ask(clip, NAMES)
        print("  You said:", text)
        note(f"  own words: {len(text.split())} words in {heard['seconds']} s, answered in {took:.2f} s")
        right = input("  How many words were wrong? Type a number and press return. ")
        note(f"  wrong words by your count: {right}")
    finally:
        stop(server)
        if os.path.exists(clip):
            os.remove(clip)
    print("\nDone. Your recordings are deleted. The numbers are in", RESULTS)


if __name__ == "__main__":
    steps = {"prepare": prepare, "speed": speed, "me": me}
    if len(sys.argv) != 2 or sys.argv[1] not in steps:
        sys.exit(__doc__)
    try:
        steps[sys.argv[1]]()
    except (KeyboardInterrupt, EOFError):
        print("\nStopped.")
