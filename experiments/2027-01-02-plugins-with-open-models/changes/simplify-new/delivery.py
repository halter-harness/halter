"""What the customer reads about when a parcel comes."""

from zones import zone


def delivery_words(country, express, weekend):
    z = zone(country)
    d = (1 if express else 2) if z == 1 else ((2 if express else 4) if z == 2 else (4 if express else 9))
    if weekend == True:
        d = d + 1
    else:
        d = d
    if d == 1:
        words = "tomorrow"
        return words
    else:
        words = "in " + str(d) + " days"
        return words
