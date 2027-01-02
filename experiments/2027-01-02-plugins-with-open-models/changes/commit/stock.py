"""What is on the shelves."""


def missing(stock, wanted):
    """The products in `wanted` of which `stock` has too few, with how many are missing."""
    return {name: count - stock.get(name, 0) for name, count in wanted.items()
            if stock.get(name, 0) < count}


def nearly_out(stock, at_least=3):
    """The products of which there are fewer than `at_least`, in the order of their names."""
    return sorted(name for name, count in stock.items() if count < at_least)
