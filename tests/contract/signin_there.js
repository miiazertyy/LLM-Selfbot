// The pages of the made-up sites somebody signs in to (signin_check.py): what is asked there, and who it says is signed in.
const tells = () => {};
function draws() {
  const x = location.hostname === "x.com";
  if (path() === "/user/me/" && state.me) history.replaceState({}, "", `/user/${state.me}/`);
  document.body.replaceChildren(...[
    el("h1", {}, state.me ? "Home" : "Sign in"),
    // Somebody else's profile is on every page there is.
    el("a", { href: "/somebody_else", role: "link" }, "Somebody else"), el("a", { href: "/user/somebody_else/" }, "u/somebody_else"), el("a", { href: "/somebody_else/" }, "Somebody"), el("a", { href: "/@somebody_else" }, "Somebody"),
    x && state.me && state.says ? el("a", { "data-testid": "AppTabBar_Profile_Link", href: `/${state.me}` }, "Profile") : null,
  ].filter(Boolean));
  if (state.comes && !state.me) does("login", {}).then(() => { location.href = state.comes; });
}
