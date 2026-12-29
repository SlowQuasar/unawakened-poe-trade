"""Makes native/app/assets/currency-poe*.png and .txt: the icon and Korean name of everything the
trade site calls currency. Needs Pillow. Run it when a league adds currency."""
import io, json, time, urllib.request
from pathlib import Path
from PIL import Image

ASSETS = Path(__file__).resolve().parents[1] / 'native/app/assets'
# Must be the same in ui/style.rs.
SIZE, COLUMNS = 40, 16

def get(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'unawakened-poe-trade'})
    return urllib.request.urlopen(request, timeout=30).read()

for game, api in (('poe1', 'trade'), ('poe2', 'trade2')):
    groups = json.loads(get(f'https://poe.kakaogames.com/api/{api}/data/static'))['result']
    entries = [e for group in groups if group['id'] == 'Currency' for e in group['entries'] if e.get('image')]
    sheet = Image.new('RGBA', (SIZE * COLUMNS, SIZE * -(-len(entries) // COLUMNS)))
    for index, entry in enumerate(entries):
        icon = Image.open(io.BytesIO(get('https://web.poecdn.com' + entry['image']))).convert('RGBA')
        icon.thumbnail((SIZE, SIZE), Image.LANCZOS)
        cell = (index % COLUMNS * SIZE, index // COLUMNS * SIZE)
        sheet.paste(icon, (cell[0] + (SIZE - icon.width) // 2, cell[1] + (SIZE - icon.height) // 2))
        time.sleep(0.05)
    sheet.save(ASSETS / f'currency-{game}.png', optimize=True)
    lines = [f"{e['id']}\t{e['text']}\n" for e in entries]
    (ASSETS / f'currency-{game}.txt').write_text(''.join(lines), encoding='utf-8', newline='\n')
    print(game, len(entries), sheet.size)
