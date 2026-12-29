"""Collects the pictures of uniques that share their base, for the choice of an unidentified one.

Writes native/data/<game>/unique-icons.tsv: English name and the rest of the address on web.poecdn.com.
The addresses come from our own items (PoE1), Exiled Exchange 2 (PoE2, MIT) and, for what those lack,
poe.ninja. Uniques that nobody lists any more stay without a picture. Run it after items.ndjson changed.
"""

import json
import urllib.parse
import urllib.request
from collections import defaultdict
from pathlib import Path

DATA = Path(__file__).resolve().parent.parent / "native/data"
PREFIX = "https://web.poecdn.com/gen/image/"
EXCHANGE = (
    "https://raw.githubusercontent.com/Kvan7/Exiled-Exchange-2/"
    "a025aebee21c7cda8076186806df482bba791204/renderer/public/data/en/items.ndjson"
)
LISTS = {
    "poe1": (["Standard"], ["Weapon", "Armour", "Accessory", "Flask", "Jewel", "Tincture", "Relic", "Map"], ""),
    "poe2": (["Conquerors of Wraeclast", "Early Access", "Standard"], ["Weapon", "Armour", "Accessor", "Flask", "Charm", "Jewel", "SanctumRelic", "Tablet"], "s"),
}


def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return answer.read().decode()


def uniques(text):
    rows = (json.loads(line) for line in text.splitlines())
    return [row for row in rows if row["namespace"] == "UNIQUE" and "refName" in row]


for game, (leagues, kinds, plural) in LISTS.items():
    icons = {}

    def add(name, icon):
        if icon and icon.startswith(PREFIX):
            icons.setdefault(name, icon.removeprefix(PREFIX))

    items = uniques((DATA / game / "ko/items.ndjson").read_text(encoding="utf-8"))
    for row in items + (uniques(get(EXCHANGE)) if game == "poe2" else []):
        add(row["refName"], row.get("icon"))
    for league in leagues:
        for kind in kinds:
            kind = f"Unique{kind}{'ie' if kind == 'Accessor' else ''}{plural}"
            query = urllib.parse.urlencode({"league": league, "type": kind})
            page = json.loads(get(f"https://poe.ninja/{game}/api/economy/stash/current/item/overview?{query}"))
            for line in page["lines"]:
                add(line["name"], line.get("icon"))
    bases = defaultdict(set)
    for row in items:
        bases[row["unique"]["base"]].add(row["refName"])
    wanted = sorted({name for names in bases.values() if len(names) > 1 for name in names})
    lines = [f"{name}\t{icons[name]}\n" for name in wanted if name in icons]
    (DATA / game / "unique-icons.tsv").write_text("".join(lines), encoding="utf-8", newline="\n")
    print(game, len(lines), "of", len(wanted), [name for name in wanted if name not in icons])
