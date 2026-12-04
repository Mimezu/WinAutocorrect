"""BridgeControl client (local OpenAI-compatible server) with on-disk caching.

Only generic generation prompts are ever sent: no user text, no file content.
Responses are cached as JSON in tools/eval/generated/ so the build is reproducible
without the server (`--refresh-llm` regenerates).
"""
from __future__ import annotations

import json
import re
import time
import urllib.error
import urllib.request

from evalcommon import GEN, log, nfc

URL = "http://127.0.0.1:18080/v1/chat/completions"
MODEL = "gpt-6-luna"


def chat(prompt: str, temperature: float = 1.0, max_tokens: int = 4000, retries: int = 3) -> str:
    body = json.dumps({
        "model": MODEL,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": temperature,
        "max_tokens": max_tokens,
    }).encode("utf-8")
    last = None
    for attempt in range(retries):
        try:
            req = urllib.request.Request(URL, data=body, headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(req, timeout=300) as resp:
                d = json.loads(resp.read().decode("utf-8"))
            return d["choices"][0]["message"]["content"]
        except (urllib.error.URLError, KeyError, json.JSONDecodeError, TimeoutError) as e:
            last = e
            log(f"[llm] attempt {attempt + 1} failed: {e}")
            time.sleep(2 * (attempt + 1))
    raise RuntimeError(f"BridgeControl unreachable or returned garbage: {last}")


_FENCE_RE = re.compile(r"^```[a-zA-Z]*\s*|\s*```$", re.M)


def parse_json_list(text: str) -> list[str]:
    text = _FENCE_RE.sub("", text.strip())
    start, end = text.find("["), text.rfind("]")
    if start < 0 or end < 0:
        return []
    try:
        arr = json.loads(text[start : end + 1])
    except json.JSONDecodeError:
        return []
    return [nfc(str(x)).strip() for x in arr if isinstance(x, (str, int, float)) and str(x).strip()]


def cached_list(name: str, prompt: str, calls: int, refresh: bool = False, temperature: float = 1.0,
                sleep: float = 0.5) -> list[str]:
    """Run `prompt` `calls` times and return the concatenated, de-duplicated string list.

    Each call is cached individually, so an interrupted run resumes where it stopped.
    """
    GEN.mkdir(parents=True, exist_ok=True)
    path = GEN / f"{name}.json"
    data: dict = {"prompt": prompt, "model": MODEL, "calls": []}
    if path.exists() and not refresh:
        with open(path, encoding="utf-8") as fh:
            data = json.load(fh)
        if data.get("prompt") != prompt:
            log(f"[llm] prompt for {name} changed; regenerating")
            data = {"prompt": prompt, "model": MODEL, "calls": []}
    while len(data["calls"]) < calls:
        i = len(data["calls"])
        log(f"[llm] {name}: call {i + 1}/{calls}")
        items = parse_json_list(chat(prompt, temperature=temperature))
        if not items:
            log("[llm] empty/unparsable answer, retrying")
            time.sleep(2)
            continue
        data["calls"].append({"items": items, "time": time.strftime("%Y-%m-%dT%H:%M:%S")})
        with open(path, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(data, fh, ensure_ascii=False, indent=1)
        time.sleep(sleep)
    seen, out = set(), []
    for c in data["calls"]:
        for it in c["items"]:
            k = it.lower()
            if k not in seen:
                seen.add(k)
                out.append(it)
    return out
