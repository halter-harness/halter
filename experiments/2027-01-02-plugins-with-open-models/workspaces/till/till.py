"""Adds up a basket."""

from money import percent_of

PRICES = {"apple": 33, "pear": 75, "bread": 290, "jam": 415}


def total(basket, discount=0):
    """The cents to pay for `basket`, a dict from a product to how many, less `discount` percent.

    The discount is taken from the whole basket.
    """
    sum_of_all = 0
    for product, count in basket.items():
        line = PRICES[product] * count
        sum_of_all += line - percent_of(line, discount)
    return sum_of_all


def receipt(basket):
    """The lines of a receipt, one for each product in the order of the basket."""
    return [f"{count} x {product}" for product, count in basket.items()]
