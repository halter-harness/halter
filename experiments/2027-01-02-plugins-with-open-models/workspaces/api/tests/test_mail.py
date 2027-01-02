import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1] / "packages/mail"))
from mail import mail  # noqa: E402


class MailTest(unittest.TestCase):
    def test_fills_in_the_name(self):
        self.assertIn("Dear Kim", mail("booked", name="Kim", day="Friday")[1])


if __name__ == "__main__":
    unittest.main()
