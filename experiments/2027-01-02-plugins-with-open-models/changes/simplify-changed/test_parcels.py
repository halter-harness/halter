import unittest

from parcels import price, price_with_cover


class PriceTest(unittest.TestCase):
    def test_goes_by_the_zone(self):
        self.assertEqual([price(one, 500) for one in ("NL", "DE", "US")], [695, 995, 1895])

    def test_adds_for_each_kilo_after_the_second(self):
        self.assertEqual([price("NL", grams) for grams in (2000, 2001, 3001)], [695, 845, 995])


class CoverTest(unittest.TestCase):
    def test_costs_nothing_up_to_50_dollars(self):
        self.assertEqual([price_with_cover("NL", 500, one) for one in (None, 0, 5000)], [695] * 3)

    def test_costs_a_fee_and_then_a_share(self):
        covered = [price_with_cover("NL", 500, one) for one in (5001, 50000, 60000)]
        self.assertEqual(covered, [945, 945, 1045])


if __name__ == "__main__":
    unittest.main()
