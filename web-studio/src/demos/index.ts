import launchIntro from "./launch-intro.html?raw";
import cards3d from "./cards-3d.html?raw";
import socialCaptions from "./social-captions.html?raw";
import dataChart from "./data-chart.html?raw";
import particleBurst from "./particle-burst.html?raw";

export const demos: { id: string; name: string; html: string }[] = [
  { id: "launch-intro", name: "Launch Intro", html: launchIntro },
  { id: "cards-3d", name: "3D Ray-Traced Cards", html: cards3d },
  { id: "social-captions", name: "Social Vertical", html: socialCaptions },
  { id: "data-chart", name: "Rainfall Chart", html: dataChart },
  { id: "particle-burst", name: "Particle Burst", html: particleBurst },
];
