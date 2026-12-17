import type { Metadata } from "next";
import "@fontsource/inter/400.css";
import "@fontsource/inter/500.css";
import "@fontsource/inter/600.css";
import "@fontsource/inter/700.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/jetbrains-mono/600.css";
import "./globals.css";

export const metadata: Metadata = {
  title: "VeriLedger: SHA-256 Merkle Audit Ledger & E-Invoice Compliance Sandbox",
  description:
    "Open-source double-entry SHA-256 Merkle audit ledger, point-in-time replay, Peppol BIS 3.0 / EU ViDA / JP-PINT validator, and redacted W3C trace waterfall sandbox.",
  icons: {
    icon: [
      { url: "/icon.svg", type: "image/svg+xml" },
      { url: "/favicon.ico", sizes: "32x32" },
    ],
  },
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="en">
      <body>
        <a className="skip-link" href="#main-workbench">
          Skip to verification workbench
        </a>
        {children}
      </body>
    </html>
  );
}
