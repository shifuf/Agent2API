<div align="center">

# Agent2API

**하나의 게이트웨이에서 여러 AI 서비스와 계정, 모델 관리**

[简体中文](../README.md) | [English](./README.en.md) | [繁體中文](./README.zh-Hant.md) | [日本語](./README.ja.md) | **한국어** | [Português (BR)](./README.pt-BR.md)

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](../LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./install.ko.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ 핵심 기능](#-핵심-기능) • [🚀 빠른 시작](#-빠른-시작) • [📦 설치와 배포](./install.ko.md)

</div>

이 프로젝트는 [Agent2API](https://github.com/aimod-cc/Agent2API)를 기반으로 한 서버 버전이며 AGPL-3.0-only 라이선스를 따릅니다. 관리자는 웹 패널에서 업스트림 서비스를 설정합니다. 앱은 게이트웨이 URL과 게이트웨이 키, 공개 모델 ID로 연결합니다.

## ✨ 핵심 기능

| 기능 | 관리 패널에서 할 수 있는 일 |
| --- | --- |
| **라우팅 그룹** | 여러 채널의 모델을 하나의 ID로 공개합니다. 순서대로 전환하거나 가중치로 트래픽을 분산할 수 있으며 같은 대화에서는 기존 계정을 우선할 수 있습니다. |
| **모델 동기화** | 모델 관리에서 저장된 채널의 모델을 조회하면 새 모델이 조회에 사용한 계정의 모델 목록에 추가됩니다. 필요한 모델을 가져오면 라우팅 그룹에서 선택할 수 있습니다. |
| **프로토콜 자동 감지** | 채널별로 활성화합니다. 업스트림이 엔드포인트를 거부하면 재시도 한도 내에서 호환 프로토콜을 시도합니다. 모델별로 지정한 프로토콜이 우선합니다. |
| **장애 조치와 일시 정지** | 오류 유형에 따라 재시도하거나 채널을 전환합니다. 연속 실패 횟수가 기준에 도달하면 대기 시간이 끝날 때까지 해당 채널을 건너뜁니다. |
| **게이트웨이 키** | 앱별로 사용 가능한 채널, 계정, 라우팅 그룹, 모델과 사용량을 제한합니다. 키를 복제하면 제한도 함께 복사됩니다. |
| **요청 추적과 비용** | 요청 타임라인에서 각 시도와 전환을 추적하고 보고서와 대조해 토큰 사용량, 캐시 적중률, 과금 배율을 확인합니다. |
| **Turn Guard** | 원본 xingchi-turn-guard 알고리즘으로 전송 전에 대화 횟수나 토큰 수에 따라 기록을 압축합니다. 계정별로 체크포인트 요약과 인계를 선택할 수 있습니다. |

예를 들어 A → B → C 순서로 시도하는 그룹을 `team-chat`으로 공개합니다. A가 일시 정지 상태라면 B부터 시작합니다. B가 응답 내용을 보내기 전에 실패하면 오류 정책, 남은 재시도 횟수와 키 권한에 따라 C를 시도합니다. 앱은 계속 `team-chat`을 요청합니다.

## 🚀 빠른 시작

이 저장소는 버전 태그별로 소스 코드를 제공합니다. 원하는 태그에서 `agent2api-server` 또는 Docker 이미지를 빌드하세요. [📦 설치와 배포](./install.ko.md)

| 단계 | 작업 |
| --- | --- |
| **관리 패널** | 채널과 계정을 추가하고 업스트림 모델을 조회한 뒤 필요한 모델을 가져옵니다. |
| **모델 공개** | 라우팅 그룹을 만들고 활성화한 다음 해당 그룹에 접근할 수 있는 게이트웨이 키를 앱에 발급합니다. |
| **클라이언트** | OpenAI 호환 클라이언트의 Base URL을 `<게이트웨이 URL>/v1`로 설정하고 게이트웨이 키와 그룹의 공개 모델 ID를 입력합니다. |

## 📄 라이선스

플러그인 저장소와 동일한 [GNU Affero General Public License v3.0(AGPL-3.0)](../LICENSE)을 사용합니다. 상업적 이용을 포함한 사용·수정·배포가 가능하며 저작권 및 라이선스 고지와 해당 소스 제공 의무를 지켜야 합니다. 수정 버전을 네트워크 서비스로 제공할 때 해당 사용자에게 그 버전의 대응 소스를 제공해야 합니다.
