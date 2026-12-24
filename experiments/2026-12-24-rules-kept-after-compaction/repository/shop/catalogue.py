"""Every item the shop sells: a thing in a material and a size."""

THINGS = {"hinge": 420, "bracket": 265, "hook": 135, "handle": 780, "latch": 610, "washer": 12}
MATERIALS = {"brass": 180, "steel": 95, "oak": 240, "nylon": 40, "copper": 205}
SIZES = {"20 mm": 0, "35 mm": 45, "50 mm": 110, "80 mm": 230, "120 mm": 415}


def names():
    """The name of every item, such as `brass hinge 35 mm`."""
    return [f"{m} {t} {s}" for m in MATERIALS for t in THINGS for s in SIZES]
