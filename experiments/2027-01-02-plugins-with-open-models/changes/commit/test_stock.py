import unittest

from stock import nearly_out


class NearlyOutTest(unittest.TestCase):
    def test_names_what_there_is_too_little_of(self):
        self.assertEqual(nearly_out({"pear": 1, "jam": 3, "apple": 0}), ["apple", "pear"])


if __name__ == "__main__":
    unittest.main()
