"""Tests of the till. Run them with `python3 -m unittest`."""

import unittest

from cart import Cart
from till import receipt, total


def cart() -> Cart:
    """A cart with two items."""
    full = Cart()
    full.add("Lamp", 30.00)
    full.add("Bulb", 4.50)
    return full


class TillTest(unittest.TestCase):
    def test_total(self):
        self.assertEqual(total(cart()), 34.50)

    def test_total_with_a_discount(self):
        self.assertEqual(total(cart(), 0.1), 31.05)

    def test_receipt(self):
        last = receipt(cart(), 0.1).splitlines()[-1]
        self.assertEqual(last, f"{'Total':<12}{31.05:>8.2f}")
