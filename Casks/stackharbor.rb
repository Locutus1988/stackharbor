cask "stackharbor" do
  version "1.6.1"
  sha256 "7e5ac4408f3b2bb7865a2f9833e3b792599825bc9154213bda9d9e206fc93ab4"

  url "https://github.com/Locutus1988/stackharbor/releases/download/v#{version}/Stackharbor_#{version}_aarch64.dmg"
  name "Stackharbor"
  desc "Docker-Verwaltung in der macOS-Menüleiste"
  homepage "https://github.com/Locutus1988/stackharbor"

  depends_on arch: :arm64

  app "Stackharbor.app"


  zap trash: [
    "~/Library/Application Support/Stackharbor",
    "~/Library/Logs/Stackharbor",
  ]
end
