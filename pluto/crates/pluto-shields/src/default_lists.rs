//! Curated built-in Brave Core-compatible EasyList / EasyPrivacy / Anti-Miner / Cookie-Banner
//! filter rules compiled directly into Pluto so ads and trackers are blocked from millisecond zero.

pub const DEFAULT_FILTER_LIST: &str = r#"
! Pluto Default Shields — Brave Core (adblock-rust) compatible syntax
! --- Major Ad Networks ---
||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||adservice.google.com^
||pagead2.googlesyndication.com^
||tpc.googlesyndication.com^
||securepubads.g.doubleclick.net^
||adnxs.com^
||adsrvr.org^
||amazon-adsystem.com^
||taboola.com^
||outbrain.com^
||criteo.com^
||criteo.net^
||pubmatic.com^
||rubiconproject.com^
||openx.net^
||casalemedia.com^
||indexww.com^
||media.net^
||yieldmo.com^
||sharethrough.com^
||mgid.com^
||revcontent.com^
||zergnet.com^
||popads.net^
||popcash.net^
||propellerads.com^
||adsterra.com^
||exoclick.com^
||juicyads.com^
||serving-sys.com^
||adform.net^
||smartadserver.com^
||33across.com^
||sovrn.com^
||lijit.com^
||bidswitch.net^
||triplelift.com^
||teads.tv^
||moatads.com^
||advertising.com^
||flashtalking.com^
||quantserve.com^
||scorecardresearch.com^

! --- Analytics & Cross-Site Trackers ---
||google-analytics.com^
||analytics.google.com^
||googletagmanager.com^$third-party
||connect.facebook.net^$third-party
||pixel.facebook.com^
||analytics.tiktok.com^
||ads-twitter.com^
||analytics.twitter.com^
||static.ads-twitter.com^
||snap.licdn.com^
||px.ads.linkedin.com^
||bat.bing.com^
||clarity.ms^$third-party
||hotjar.com^
||fullstory.com^
||mixpanel.com^$third-party
||segment.io^$third-party
||cdn.segment.com^$third-party
||amplitude.com^$third-party
||heapanalytics.com^
||mouseflow.com^
||luckyorange.com^
||crazyegg.com^
||inspectlet.com^
||logrocket.io^
||newrelic.com^$third-party
||nr-data.net^
||bugsnag.com^$third-party
||demdex.net^
||omtrdc.net^
||2o7.net^
||bluekai.com^
||krxd.net^
||exelator.com^
||lotame.com^
||crwdcntrl.net^
||eyeota.net^
||tapad.com^
||rlcdn.com^
||branch.io^$third-party
||adjust.com^$third-party
||appsflyer.com^$third-party
||onesignal.com^$third-party
||braze.com^$third-party
||intercom.io^$third-party
||mc.yandex.ru^
||ymetrica1.com^
||statcounter.com^
||histats.com^
||chartbeat.com^
||chartbeat.net^
||parsely.com^

! --- Path / Pattern Rules ---
/ads/*$third-party
/adserver/*$third-party
/pagead/*
/telemetry/*$third-party
/tracking/pixel*$image
/collect?v=*$xhr
/gtag/js*$script,third-party
/fbevents.js$script,third-party

! --- Crypto Miners ---
||coinhive.com^
||coin-hive.com^
||cryptoloot.pro^
||jsecoin.com^
||minero.cc^
||webminepool.com^
||monerominer.rocks^

! --- Social Widgets (Standard/Strict) ---
||platform.twitter.com/widgets.js$script,third-party
||platform.linkedin.com/in.js$script,third-party

! --- Cookie & Consent Annoyances ---
||cdn.cookielaw.org^$third-party
||consent.cookiebot.com^$third-party
||cdn.privacy-mgmt.com^$third-party
||cmp.quantcast.com^$third-party
||consent.trustarc.com^$third-party
||fundingchoicesmessages.google.com^$third-party

! --- Cosmetic Element Hiding (Brave/uBO style) ---
##.adsbygoogle
##ins.adsbygoogle
##.ad-banner
##.ad-container
##.ad-wrapper
##.ad-slot
##.sponsored-content
##.taboola-widget
##.OUTBRAIN
##[id^="div-gpt-ad"]
##[data-ad-slot]
##[data-testid="cookie-banner"]
##.cookie-consent-banner
##.onetrust-pc-dark-filter
##.trc_rbox_outer

! --- Safe Exceptions (prevent site breakage) ---
@@||accounts.google.com^
@@||challenges.cloudflare.com^
@@||fonts.googleapis.com^
@@||fonts.gstatic.com^
@@||ajax.googleapis.com^
"#;
