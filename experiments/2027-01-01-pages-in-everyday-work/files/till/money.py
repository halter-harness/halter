"""Two ways to round an amount to cents."""

from decimal import ROUND_HALF_UP, Decimal


def rounded(amount: float) -> float:
    """Rounds `amount` with Python's own rule, where a half goes to the even cent."""
    return round(amount, 2)


def rounded_half_up(amount: float) -> float:
    """Rounds `amount` as shops do, where a half goes up."""
    return float(Decimal(str(amount)).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP))
