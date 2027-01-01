// Keeps the tab's own secret and goes on to the page. A redirect would do neither: the browser came
// from a file, and leaves a strict cookie out until a page of this address asks for the next one.
"use strict";

const { secret, to } = document.body.dataset;
sessionStorage.setItem("halter", secret);
location.replace(to);
