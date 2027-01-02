Commands of this session can use these credentials of the user: {names}. A command gets a
stand-in for one only when its call lists the name in `grants`. The stand-in works as the login
in the header of an https request to the credential's own servers, and only until the command
ends, so never save it. When a call is refused because nobody named a server, list the exact host
with the name, as in `NAME@api.example.com`.
