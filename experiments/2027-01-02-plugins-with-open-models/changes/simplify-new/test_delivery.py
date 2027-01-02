import unittest

from delivery import delivery_words


class DeliveryWordsTest(unittest.TestCase):
    def test_goes_by_zone_and_speed(self):
        words = [delivery_words(one, fast, False) for one in ("NL", "BE", "US") for fast in (True, False)]
        days = ["in 2 days", "in 2 days", "in 4 days", "in 4 days", "in 9 days"]
        self.assertEqual(words, ["tomorrow", *days])

    def test_a_weekend_adds_a_day(self):
        self.assertEqual(delivery_words("NL", True, True), "in 2 days")


if __name__ == "__main__":
    unittest.main()
