import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  // Proxy API requests to Rust backend in development
  async rewrites() {
    return [
      {
        source: "/api/:path*",
        destination: "http://localhost:3000/api/:path*",
      },
      {
        source: "/health",
        destination: "http://localhost:3000/health",
      },
    ];
  },
};

export default nextConfig;
