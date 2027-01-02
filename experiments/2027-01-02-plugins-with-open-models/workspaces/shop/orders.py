"""Orders to the suppliers."""


def order_lines(missing):
    """One line of an order for each product in `missing`, in the order of their names."""
    return [f"{name};{missing[name]}" for name in sorted(missing)]
