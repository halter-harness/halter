"""The till: what a cart costs and the receipt for it."""

from cart import Cart
from money import rounded


def total(cart: Cart, discount: float = 0) -> float:
    """What the customer pays for `cart` after a `discount` between 0 and 1."""
    return rounded(cart.sum() * (1 - discount))


def receipt(cart: Cart, discount: float = 0) -> str:
    """The lines that the printer gets for `cart`."""
    lines = [f"{name:<12}{price:>8.2f}" for name, price in cart.items]
    lines.append(f"{'Total':<12}{total(cart):>8.2f}")
    return "\n".join(lines)
