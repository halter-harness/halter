"""Customers. Each is a dict with a name, an email address and the day they joined."""


def new_customer(name, email, joined):
    """A customer, with the email address in lower case."""
    return {"name": name.strip(), "email": email.strip().lower(), "joined": joined}


def find_customer(customers, email):
    """The customer with an email address, or None."""
    wanted = email.strip().lower()
    return next((one for one in customers if one["email"] == wanted), None)


def initials(customer):
    """The first letters of a customer's names, such as `AB`."""
    return "".join(part[0].upper() for part in customer["name"].split())
