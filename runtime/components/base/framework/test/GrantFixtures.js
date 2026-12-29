// A spec must install policy as an instance administrator even when it disables artifact checks.
// Return to the previous test identity before exercising any service under the new grant.
function install(writeGrants) {
    const previous = ec.user.username
    if (!ec.user.internalLoginUser("john.doe")) throw new Error("Could not sign in to install the test grants")
    try {
        return writeGrants()
    } finally {
        if (!ec.user.logoutLocal()) throw new Error("Could not end the grant administrator session")
        if (previous && !ec.user.internalLoginUser(previous)) throw new Error("Could not restore the test user")
    }
}
;({install})
