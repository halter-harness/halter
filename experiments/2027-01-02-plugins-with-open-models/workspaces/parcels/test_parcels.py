import unittest

from parcels import price


class PriceTest(unittest.TestCase):
    def test_goes_by_the_zone(self):
        self.assertEqual([price(one, 500) for one in ("NL", "DE", "US")], [695, 995, 1895])

    def test_adds_for_each_kilo_after_the_second(self):
        self.assertEqual([price("NL", grams) for grams in (2000, 2001, 3001)], [695, 845, 995])


if __name__ == "__main__":
    unittest.main()
