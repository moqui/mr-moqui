// The account's Devices list shows each device's offline map packages (plans/archive/Maps-Offline.md §4; /qapps/clientDevices,
// org.moqui.maps.MapSourceServices get#DevicePackages, MapPackages.js devicePackages): a device lists the packages its own
// key downloaded (MapPackageDownload), each once at the newest revision it took and marked when built again since; a
// download from a browser (no device key), a row of a package not the user's and another user's devices and downloads
// never show, also a row naming one of the user's device keys under another user; a renewed key keeps its device's packages
// (user::renew_device_key moves its rows to the new key). The download's record itself is MapsPackages'.
// Run: ./moq test framework --spec MapsDevicePackages
const OWNER = "MAPS_DEVPKG_OWNER"
const OTHER = "MAPS_DEVPKG_OTHER"
const USERS = [OWNER, OTHER]
const REGION = "MAPS_DEVPKG_REGION"
const CITY = "MAPS_DEVPKG_CITY"
const OTHERS = "MAPS_DEVPKG_OTHERS"
const PACKAGE = "moqui.maps.MapPackage"
const DOWNLOAD = "moqui.maps.MapPackageDownload"
const LOGIN_KEY = "moqui.security.UserLoginKey"
const WEBROOT = "component://webroot/screen/webroot.xml"
const usernameOf = userId => userId.toLowerCase().replace(/_/g, ".")

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setAll(fields).createOrUpdate())
const keyHashes = userId =>
    sys(() =>
        Array.from(ec.entity.find(LOGIN_KEY).condition("userId", userId).useCache(false).list()).map(row => String(row.loginKey))
    )
// a device key of the user's as the REST login's createLoginKey with deviceName makes it: the key and its stored hash
function deviceKey(userId, deviceName) {
    ec.user.internalLoginUser(usernameOf(userId))
    const before = keyHashes(userId)
    const key = ec.user.getLoginKey()
    const hash = keyHashes(userId).find(found => !before.includes(found))
    sys(() => {
        const row = ec.entity.find(LOGIN_KEY).condition("loginKey", hash).one()
        row.deviceName = deviceName
        row.update()
    })
    return {key, hash, deviceName}
}
let downloadCount = 0
// a download as get#PackageAccess records it, its last request minutesAgo
function downloaded(packageId, revision, userId, device, minutesAgo) {
    const at = new Date(Date.now() - minutesAgo * 60000)
    make(DOWNLOAD, {
        mapPackageDownloadId: "MAPS_DEVPKG_" + ++downloadCount,
        packageId,
        revision,
        userId,
        userLoginKey: device ? device.hash : null,
        deviceName: device ? device.deviceName : null,
        firstRequestDate: at,
        lastRequestDate: at
    })
}
// a request of the app to a /qapps transition, signed in by the device's key and with it in its login_key header
function app(userId, transition, key, method) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser(usernameOf(userId))
    if (!ec.user.loginUserKey(key)) return {status: 401, json: null}
    const str = ec.screen.makeTest().rootScreen(WEBROOT).header("login_key", key).render("qapps/" + transition, {}, method)
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {status: str.status, json, text: json ? null : String(str.output || "").slice(0, 300)}
}
const listed = (userId, device) => app(userId, "clientDevices", device.key, "get")
// a device row of the list by its name, and its packages as the test compares them
const named = (answer, deviceName) => Array.from(answer.json?.deviceList || []).find(row => row.deviceName === deviceName) || {}
const packagesOf = row =>
    Array.from(row.packageList || []).map(entry => ({
        packageId: String(entry.packageId),
        name: String(entry.name),
        revision: Number(entry.revision),
        packageRevision: Number(entry.packageRevision),
        outdated: entry.outdated === true
    }))

let phone
let laptop
let tablet
let othersPhone

spec({
    setupSpec() {
        sys(() => {
            for (const userId of USERS)
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0)
                    ec.entity
                        .makeValue("moqui.security.UserAccount")
                        .setAll({
                            userId,
                            username: usernameOf(userId),
                            userFullName: "Device packages " + userId.slice(14),
                            disabled: "N"
                        })
                        .create()
        })
        const built = new Date(Date.now() - 86400000)
        for (const [packageId, ownerUserId, name, revision] of [
            [REGION, OWNER, "Spec region", 2],
            [CITY, OWNER, "Spec city", 1],
            [OTHERS, OTHER, "Other's region", 1]
        ])
            make(PACKAGE, {
                packageId,
                ownerUserId,
                name,
                statusId: "MapPkgReady",
                revision,
                west: 10,
                south: 10,
                east: 20,
                north: 20,
                minZoom: 0,
                maxZoom: 3,
                builtDate: built,
                createdDate: built
            })
        phone = deviceKey(OWNER, "Spec phone")
        laptop = deviceKey(OWNER, "Spec laptop")
        tablet = deviceKey(OWNER, "Spec tablet")
        othersPhone = deviceKey(OTHER, "Other's phone")
        // the phone took the region's both revisions and the city; the laptop the region's first, before its rebuild
        downloaded(REGION, 1, OWNER, phone, 300)
        downloaded(REGION, 2, OWNER, phone, 60)
        downloaded(CITY, 1, OWNER, phone, 30)
        downloaded(REGION, 1, OWNER, laptop, 200)
        // a browser's download names no device; a row of the owner's naming a package not theirs shows nowhere
        downloaded(CITY, 1, OWNER, null, 10)
        downloaded(OTHERS, 1, OWNER, tablet, 10)
        // the other user's download on their own phone, and a row naming the owner's phone under the other user
        downloaded(OTHERS, 1, OTHER, othersPhone, 20)
        downloaded(OTHERS, 1, OTHER, phone, 20)
        // the owner's own row naming the other user's phone: not a device of the owner's
        downloaded(CITY, 1, OWNER, othersPhone, 20)
        ec.message.clearErrors()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.user.logoutLocal()
        ec.artifactExecution.disableAuthz()
        const del = (entity, field, values) => {
            try {
                ec.entity.find(entity).condition(field, "in", values).deleteAll()
            } catch (err) {
                log.warn("MapsDevicePackages cleanup: " + entity + " not deleted: " + (err?.message ?? err))
            }
        }
        del(DOWNLOAD, "userId", USERS)
        del(PACKAGE, "ownerUserId", USERS)
        const keys = USERS.flatMap(keyHashes)
        if (keys.length) del("moqui.security.UserLoginKeyUse", "loginKey", keys)
        del(LOGIN_KEY, "userId", USERS)
        del("moqui.security.UserLoginHistory", "userId", USERS)
        del("moqui.security.UserAccount", "userId", USERS)
        ec.message.clearErrors()
    }
})

feature("each of the user's devices lists the offline maps its own key downloaded, once each at its newest revision", {
    when() {
        const answer = listed(OWNER, phone)
        return {
            answer,
            onPhone: packagesOf(named(answer, "Spec phone")),
            current: named(answer, "Spec phone").current,
            onLaptop: packagesOf(named(answer, "Spec laptop")),
            tabletRow: named(answer, "Spec tablet"),
            names: Array.from(answer.json?.deviceList || []).map(row => row.deviceName),
            texts: Array.from(named(answer, "Spec phone").packageList || []).map(entry => String(entry.lastText || ""))
        }
    },
    then({answer, onPhone, current, onLaptop, tabletRow, names, texts}) {
        answer.status == 200
        current == true
        // by name: the city before the region; the region once, at the revision the phone took last
        JSON.stringify(onPhone) ==
            JSON.stringify([
                {packageId: CITY, name: "Spec city", revision: 1, packageRevision: 1, outdated: false},
                {packageId: REGION, name: "Spec region", revision: 2, packageRevision: 2, outdated: false}
            ])
        // the laptop holds the region's first revision, built again since; the other user's phone's row is not its
        JSON.stringify(onLaptop) ==
            JSON.stringify([{packageId: REGION, name: "Spec region", revision: 1, packageRevision: 2, outdated: true}])
        // the tablet downloaded only a package that is not the user's: listed, with none
        tabletRow.deviceName == "Spec tablet"
        Array.from(tabletRow.packageList).length == 0
        // the user's own devices alone
        !names.includes("Other's phone")
        texts.every(value => value.length > 0)
    }
})

feature("another user sees only their own devices and downloads, and the service acts on the signed-in user's own", {
    when() {
        const answer = listed(OTHER, othersPhone)
        // the service as the other user, by the other user's request: none of the owner's keys
        const direct = sys(() => call("org.moqui.maps.MapSourceServices.get#DevicePackages", {}))
        return {
            answer,
            names: Array.from(answer.json?.deviceList || []).map(row => row.deviceName),
            onPhone: packagesOf(named(answer, "Other's phone")),
            directKeys: Array.from(direct.devicePackageList || []).map(entry => String(entry.loginKey)),
            noUser: sys(() => {
                ec.user.logoutLocal()
                return Array.from(call("org.moqui.maps.MapSourceServices.get#DevicePackages", {}).devicePackageList || []).length
            })
        }
    },
    then({answer, names, onPhone, directKeys, noUser}) {
        answer.status == 200
        JSON.stringify(names) == JSON.stringify(["Other's phone"])
        // the owner's city on this phone's key is the owner's row, not this user's
        JSON.stringify(onPhone) ==
            JSON.stringify([{packageId: OTHERS, name: "Other's region", revision: 1, packageRevision: 1, outdated: false}])
        JSON.stringify(directKeys) == JSON.stringify([othersPhone.hash])
        noUser == 0
    }
})

feature("a renewed device key keeps its device's offline maps", {
    when() {
        const renewed = app(OWNER, "renewClientDevice", laptop.key, "post")
        const newKey = renewed.json && renewed.json.loginKey
        const answer = newKey ? listed(OWNER, {key: newKey}) : {json: null}
        const rows = sys(() =>
            Array.from(
                ec.entity.find(DOWNLOAD).condition("userId", OWNER).condition("packageId", REGION).condition("revision", 1).list()
            ).map(row => String(row.userLoginKey))
        )
        return {renewed, newKey, answer, laptopRow: named(answer, "Spec laptop"), rows}
    },
    then({renewed, newKey, answer, laptopRow, rows}) {
        renewed.status == 200
        newKey != null
        // listed once, by its new key, this app's own, with the region it took before the renewal
        Array.from(answer.json.deviceList).filter(row => row.deviceName === "Spec laptop").length == 1
        laptopRow.current == true
        laptopRow.loginKey != laptop.hash
        JSON.stringify(packagesOf(laptopRow)) ==
            JSON.stringify([{packageId: REGION, name: "Spec region", revision: 1, packageRevision: 2, outdated: true}])
        !rows.includes(laptop.hash)
        rows.includes(String(laptopRow.loginKey))
    }
})
