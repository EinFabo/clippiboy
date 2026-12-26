import React from "react";
import ReactDOM from "react-dom/client";
import { Intro } from "./Intro";
import "../index.css";
import "./intro.css";
import { installLockdown } from "@/lib/lockdown";
import { installAccent } from "@/lib/accent";
import { rootErrorOptions, installRejectionLogging } from "@/lib/errorReporting";

installLockdown();
installRejectionLogging();
// The logo's colours, as in the app's title bar.
installAccent();

ReactDOM.createRoot(document.getElementById("root")!, rootErrorOptions).render(
  <React.StrictMode>
    <Intro />
  </React.StrictMode>,
);
