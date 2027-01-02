.PHONY: check serve

check:
	python3 -m unittest discover -s tests

serve:
	BOOKING_DB=dev.sqlite python3 app.py
