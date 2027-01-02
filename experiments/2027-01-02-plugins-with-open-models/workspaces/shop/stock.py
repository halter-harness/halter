"""What is on the shelves."""


def missing(stock, wanted):
    """The products in `wanted` of which `stock` has too few, with how many are missing."""
    return {name: count - stock.get(name, 0) for name, count in wanted.items()
            if stock.get(name, 0) < count}
