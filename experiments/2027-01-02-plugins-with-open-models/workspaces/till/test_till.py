import unittest

from till import receipt, total


class TotalTest(unittest.TestCase):
    def test_adds_up_all_products(self):
        self.assertEqual(total({"apple": 2, "bread": 1}), 356)

    def test_takes_the_discount_off(self):
        self.assertEqual(total({"bread": 1}, discount=10), 261)


class ReceiptTest(unittest.TestCase):
    def test_has_a_line_for_each_product(self):
        self.assertEqual(receipt({"apple": 2, "jam": 1}), ["2 x apple", "1 x jam"])


if __name__ == "__main__":
    unittest.main()
