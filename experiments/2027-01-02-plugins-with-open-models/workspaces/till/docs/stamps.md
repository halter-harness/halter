# Loyalty stamps

A customer gets one stamp for each whole $5.00 they pay. Ten stamps make a voucher of $4.00.

- `stamps.py` holds the rules. It uses whole cents, as the rest of the till does.
- `earned(cents)` gives the stamps for one payment: $4.99 gives 0, $5.00 gives 1, $14.99 gives 2.
- `redeem(stamps)` gives the vouchers in cents and the stamps left: 23 stamps give 800 and 3.
- The receipt gets a last line, `Stamps: 2`, when at least one stamp was earned. It gets none at 0.
- A payment made with a voucher earns stamps only on what is paid beside it.

Python 3.9 or later, and no packages.
